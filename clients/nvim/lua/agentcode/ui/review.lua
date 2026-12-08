-- Review (docs/clients.md section 2.5): after a turn that changed files the
-- files go to the quickfix list with their added and removed counts, the
-- buffers of those files are reloaded (unsaved ones are marked instead) and
-- `User AgentCodeFilesChanged` fires. `:AgentCode revert` restores files to
-- before a turn after showing what will change. The diff view is in
-- agentcode.ui.diff.

local client = require("agentcode.client")
local config = require("agentcode.config")
local events = require("agentcode.events")
local patch = require("agentcode.patch")
local reload = require("agentcode.reload")
local safe = require("agentcode.text")

local M = {}

local function notify(msg, level)
  require("agentcode.text").notify(msg, level)
end

-- The last changes seen per session: { turn = turn, files = FileDiff[] }.
M.last = {} ---@type table<string, {turn: table, files: table[]}>

--- The directory the session's paths are relative to: its workspace, else
--- its project's root.
---@param session agentcode.Session
---@return string|nil
function M.root(session)
  local info = session.state.session or {}
  if info.workspace and info.workspace.path then
    return info.workspace.path
  end
  for _, p in pairs(require("agentcode.projects").cache) do
    if type(p) == "table" and p.id == info.project_id and p.root then
      return p.root
    end
  end
  return nil
end

--- The absolute path of a workspace-relative path.
---@param session agentcode.Session
---@param rel string
---@return string
function M.abs(session, rel)
  if rel:sub(1, 1) == "/" then
    return rel
  end
  local root = M.root(session) or vim.fn.getcwd()
  -- No `$VAR` expansion: a file named `$HOME` is that file.
  return vim.fs.normalize(root .. "/" .. rel, { expand_env = false })
end

--- The first line of the turn's prompt, for pickers.
---@param session agentcode.Session
---@param turn table
---@return string
function M.prompt_text(session, turn)
  for _, item in ipairs(session.state:turn_items(turn.id)) do
    if item.kind == "user_message" then
      for _, b in ipairs(item.content or {}) do
        if b.type == "text" and type(b.text) == "string" then
          -- The mock's script lines are noise; any other first line is fine.
          for line in b.text:gmatch("[^\n]+") do
            if vim.trim(line) ~= "" then
              return vim.trim(line)
            end
          end
        end
      end
    end
  end
  return ""
end

--- "Turn 2 · fix the test · +3 -1 in 2 files · undone"
---@param session agentcode.Session
---@param turn table
---@return string
function M.describe_turn(session, turn)
  local parts = { "Turn " .. tostring((turn.index or 0) + 1) }
  local text = M.prompt_text(session, turn)
  if text ~= "" then
    parts[#parts + 1] = text:sub(1, 60)
  end
  local c = turn.usage and turn.usage.changes
  if c and (c.files or 0) > 0 then
    parts[#parts + 1] = string.format(
      "+%d -%d in %d file%s",
      c.added or 0,
      c.removed or 0,
      c.files,
      c.files == 1 and "" or "s"
    )
  end
  if turn.status and turn.status ~= "completed" then
    parts[#parts + 1] = turn.status
  end
  if turn.rewound_at then
    parts[#parts + 1] = "undone"
  end
  return table.concat(parts, " · ")
end

--- The turn an argument names: a number as shown in the session buffer
--- ("Turn 2"), a turn id, or nil for none.
---@param session agentcode.Session
---@param arg string|nil
---@return table|nil
function M.resolve_turn(session, arg)
  if not arg or arg == "" then
    return nil
  end
  local n = tonumber(arg)
  for _, turn in ipairs(session.state.turns) do
    if turn.id == arg or (n and (turn.index or 0) + 1 == n) then
      return turn
    end
  end
  return nil
end

--- Turn numbers for completion.
---@param session agentcode.Session|nil
---@return string[]
function M.turn_numbers(session)
  local out = {}
  if session then
    for _, turn in ipairs(session.state.turns) do
      out[#out + 1] = tostring((turn.index or 0) + 1)
    end
  end
  return out
end

--- True when a turn has checkpoints on both sides.
---@param turn table
---@return boolean
function M.has_checkpoints(turn)
  local c = turn.checkpoint
  return type(c) == "table" and c.before ~= nil and c.after ~= nil
end

--- The files a turn changed, from its tool calls' diffs (for a project
--- without checkpoints).
---@param session agentcode.Session
---@param turn table
---@return table[] FileDiff-like entries
function M.files_from_items(session, turn)
  local by_path, order = {}, {}
  for _, item in ipairs(session.state:turn_items(turn.id)) do
    if item.kind == "tool_call" then
      for _, c in ipairs(item.content or {}) do
        if type(c) == "table" and c.type == "diff" and c.path then
          local f = by_path[c.path]
          if not f then
            f = { path = c.path, added = 0, removed = 0, change = "modified", unified = "" }
            by_path[c.path] = f
            order[#order + 1] = f
          end
          f.added = f.added + (c.added or 0)
          f.removed = f.removed + (c.removed or 0)
          if f.unified == "" then
            f.unified = c.unified or ""
          end
        end
      end
    end
  end
  return order
end

--- `cb(err, files)` with the files a turn changed (FileDiff entries).
---@param session agentcode.Session
---@param turn table
---@param cb fun(err: table|nil, files: table[]|nil)
function M.turn_files(session, turn, cb)
  if not M.has_checkpoints(turn) then
    cb(nil, M.files_from_items(session, turn))
    return
  end
  client.call("workspace/diff", {
    session_id = session.id,
    from = turn.id,
    to = turn.id,
  }, function(err, result)
    if err then
      cb(err, nil)
      return
    end
    cb(nil, (result and result.files) or {})
  end)
end

--- Quickfix items for changed files.
---@param session agentcode.Session
---@param files table[]
---@return table[]
function M.qf_items(session, files)
  local items = {}
  for _, f in ipairs(files) do
    local text = string.format(
      "%s +%d -%d",
      tostring(f.change or "modified"),
      tonumber(f.added) or 0,
      tonumber(f.removed) or 0
    )
    if f.old_path then
      text = text .. " (from " .. tostring(f.old_path) .. ")"
    end
    if f.binary then
      text = text .. " (binary)"
    end
    local path = tostring(f.path)
    if safe.has_control(path) then
      -- The name stays exact, so the entry opens the right file (as data:
      -- jumping to an entry never reads its name as a command); the text
      -- says what the name holds.
      -- Raw here: the whole text is made visible once, below.
      text = text .. " (the name holds control characters: " .. path .. ")"
    end
    items[#items + 1] = {
      filename = M.abs(session, path),
      lnum = f.change == "deleted" and 1 or patch.first_line(f.unified),
      col = 1,
      text = safe.one_line(text),
      -- No `pattern`: an entry jumps to its line number, never searches.
      user_data = { agentcode = { session_id = session.id, path = path } },
    }
  end
  return items
end

--- Puts changed files in the quickfix list.
---@param session agentcode.Session
---@param title string
---@param files table[]
function M.set_quickfix(session, title, files)
  vim.fn.setqflist({}, " ", {
    title = "agentcode: " .. safe.one_line(title),
    items = M.qf_items(session, files),
  })
  if config.get().review.open_quickfix then
    vim.cmd.copen({ mods = { split = "botright" } })
    vim.cmd.wincmd("p")
  end
end

--- Handles files the agent (or a revert) changed: quickfix, reload, event.
---@param session agentcode.Session
---@param turn table|nil
---@param files table[]
---@param opts {title: string|nil, why: string|nil, quickfix: boolean|nil}|nil
function M.apply_changes(session, turn, files, opts)
  opts = opts or {}
  if #files == 0 then
    return
  end
  require("agentcode.machines").resolve_session(session, function(machine_id)
    if machine_id then
      M.apply_remote_changes(session, turn, files, opts, machine_id)
    else
      M.apply_local_changes(session, turn, files, opts)
    end
  end)
end

--- The changes of a session on another computer: its files are there, so
--- nothing here is reloaded; the quickfix list points into the diff text.
function M.apply_remote_changes(session, turn, files, opts, machine_id)
  local cfg = config.get().review
  local current = require("agentcode.sessions").current_id == session.id
  require("agentcode.ui.remote").show_files(
    session,
    opts.title or "changes",
    files,
    cfg.quickfix and opts.quickfix ~= false and current
  )
  events.fire("FilesChanged", {
    session_id = session.id,
    turn_id = turn and turn.id or nil,
    files = files,
    paths = {},
    machine_id = machine_id,
  })
end

--- The changes of a session on this computer: quickfix, reload, event.
function M.apply_local_changes(session, turn, files, opts)
  local cfg = config.get().review
  local current = require("agentcode.sessions").current_id == session.id
  if cfg.quickfix and opts.quickfix ~= false and current then
    M.set_quickfix(session, opts.title or "changes", files)
  end
  local paths = {}
  for _, f in ipairs(files) do
    paths[#paths + 1] = M.abs(session, f.path)
  end
  if cfg.reload then
    reload.files_changed(paths, opts.why)
  end
  events.fire("FilesChanged", {
    session_id = session.id,
    turn_id = turn and turn.id or nil,
    files = files,
    paths = paths,
  })
end

--- After a completed turn: when it changed files, review them.
---@param session agentcode.Session
---@param turn table
function M.on_turn_completed(session, turn)
  local changes = turn.usage and turn.usage.changes
  local changed
  if changes then
    changed = (changes.files or 0) > 0
  else
    changed = #M.files_from_items(session, turn) > 0
  end
  if not changed then
    return
  end
  M.turn_files(session, turn, function(err, files)
    if err or not files or #files == 0 then
      return
    end
    M.last[session.id] = { turn = turn, files = files }
    local added, removed = 0, 0
    for _, f in ipairs(files) do
      added = added + (f.added or 0)
      removed = removed + (f.removed or 0)
    end
    local title = string.format(
      "Turn %d changed %d file%s (+%d -%d)",
      (turn.index or 0) + 1,
      #files,
      #files == 1 and "" or "s",
      added,
      removed
    )
    M.apply_changes(session, turn, files, { title = title })
    if require("agentcode.sessions").current_id == session.id then
      local elsewhere = require("agentcode.machines").of_session(session)
      if elsewhere then
        notify(
          title
            .. " on "
            .. require("agentcode.machines").name(elsewhere)
            .. ": :copen lists them, :AgentCode diff shows the diff text"
        )
      else
        notify(title .. ": :copen lists them, :AgentCode diff compares")
      end
    end
  end)
end

local WRITES = { edit = true, delete = true, move = true }

--- While a turn runs: when a tool call that writes files completes, reload
--- the unmodified buffers of the files it names. Buffers with unsaved
--- changes wait for the end of the turn, whose checkpoint diff says for
--- certain whether their file changed.
---@param session agentcode.Session
---@param item table
function M.on_item_completed(session, item)
  if item.kind ~= "tool_call" or not WRITES[(item.tool or {}).kind] then
    return
  end
  if not config.get().review.reload then
    return
  end
  local machine_id, known = require("agentcode.machines").of_session(session)
  if machine_id or not known then
    -- On another computer (or maybe): its files are not here. A session
    -- whose computer is not yet known waits for the end of the turn.
    return
  end
  local seen = {}
  local function add(path)
    if type(path) == "string" and path ~= "" then
      seen[M.abs(session, path)] = true
    end
  end
  for _, c in ipairs(item.content or {}) do
    if type(c) == "table" and c.type == "diff" then
      add(c.path)
    end
  end
  for _, loc in ipairs(item.locations or {}) do
    add(loc.path)
  end
  for path in pairs(seen) do
    local buf = reload.find_buffer(path)
    if buf and not (vim.uv or vim.loop).fs_stat(path) then
      -- Deleted: marked, never left silently stale.
      reload.files_changed({ path })
    elseif buf and not vim.bo[buf].modified then
      reload.reload_buffer(buf)
    end
  end
end

--- Attaches review to a session.
---@param session agentcode.Session
function M.attach(session)
  session:on("turn.completed", function(turn)
    if type(turn) == "table" then
      M.on_turn_completed(session, turn)
    end
  end)
  session:on("item.completed", function(item)
    if type(item) == "table" then
      M.on_item_completed(session, item)
    end
  end)
end

--- Turns a revert can go back to (agentcode.ui.revert).
---@param session agentcode.Session
---@return table[]
function M.revert_points(session)
  return require("agentcode.ui.revert").revert_points(session)
end

--- Reverts to before `turn` after showing what changes and asking
--- (agentcode.ui.revert).
---@param session agentcode.Session
---@param turn table|nil
---@param cb fun(err: table|nil, result: table|nil)|nil
function M.revert(session, turn, cb)
  return require("agentcode.ui.revert").revert(session, turn, cb)
end

return M
