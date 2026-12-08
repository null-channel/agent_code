-- Files of a session on another computer (architecture.md, O4): they are
-- there, not here, so nothing opens, reloads, diffs against or writes a
-- local path of the same name. What the protocol gives is shown instead:
-- the diff text, in a scratch buffer, with the quickfix list pointing at
-- each file's part of it.

local client = require("agentcode.client")
local text = require("agentcode.text")

local api = vim.api

local M = {}

local function notify(msg, level)
  text.notify(msg, level)
end

--- The machine a session is on, or nil when it is here (or may be: its
--- project is not held and the server relays no machines).
---@param session agentcode.Session
---@return string|nil
function M.machine(session)
  return (require("agentcode.machines").of_session(session))
end

--- The one line that says why a file of the session is not opened here.
---@param machine_id string
---@return string
function M.why(machine_id)
  return "the session runs on "
    .. require("agentcode.machines").name(machine_id)
    .. ": its files are there, not opened here; showing the diff text"
end

--- The lines of the diff text of `files` (FileDiff entries), and the line
--- each file's part starts on.
---@param files table[]
---@return string[] lines, integer[] starts
function M.lines(files)
  local lines, starts = {}, {}
  for _, f in ipairs(files) do
    starts[#starts + 1] = #lines + 1
    local head = string.format(
      "%s %s +%d -%d",
      tostring(f.change or "modified"),
      text.one_line(tostring(f.path)),
      tonumber(f.added) or 0,
      tonumber(f.removed) or 0
    )
    if f.old_path then
      head = head .. " (from " .. text.one_line(tostring(f.old_path)) .. ")"
    end
    if f.binary then
      head = head .. " (binary)"
    end
    lines[#lines + 1] = head
    local unified = type(f.unified) == "string" and f.unified or ""
    for _, l in ipairs(vim.split(unified, "\n", { plain = true })) do
      lines[#lines + 1] = (l:gsub("\r$", ""))
    end
    if lines[#lines] == "" then
      lines[#lines] = nil
    end
    lines[#lines + 1] = ""
  end
  if #lines == 0 then
    lines = { "no file changed" }
  end
  return lines, starts
end

--- The scratch buffer holding a session's diff text, made or refilled.
---@param session agentcode.Session
---@param lines string[]
---@return integer buf
function M.buffer(session, lines)
  local name = "agentcode://changes/" .. session.id
  local buf
  for _, b in ipairs(api.nvim_list_bufs()) do
    if api.nvim_buf_get_name(b) == name then
      buf = b
      break
    end
  end
  if not buf then
    buf = api.nvim_create_buf(false, true)
    pcall(api.nvim_buf_set_name, buf, name)
    vim.bo[buf].buftype = "nofile"
    vim.bo[buf].bufhidden = "hide"
    vim.bo[buf].swapfile = false
    -- The text is the server's: no modeline in it may take effect.
    vim.bo[buf].modeline = false
  end
  vim.bo[buf].modifiable = true
  api.nvim_buf_set_lines(buf, 0, -1, false, lines)
  vim.bo[buf].modifiable = false
  vim.bo[buf].filetype = "diff"
  return buf
end

--- Puts the diff text of `files` in the session's scratch buffer and the
--- quickfix list (each entry at its file's part of the text, never at a
--- file here). Returns the buffer.
---@param session agentcode.Session
---@param title string
---@param files table[]
---@param quickfix boolean
---@return integer buf
function M.show_files(session, title, files, quickfix)
  local lines, starts = M.lines(files)
  local buf = M.buffer(session, lines)
  if quickfix then
    local items = {}
    for i, f in ipairs(files) do
      items[#items + 1] = {
        bufnr = buf,
        lnum = starts[i],
        col = 1,
        text = text.one_line(
          string.format(
            "%s %s +%d -%d",
            tostring(f.change or "modified"),
            tostring(f.path),
            tonumber(f.added) or 0,
            tonumber(f.removed) or 0
          )
        ),
        user_data = { agentcode = { session_id = session.id, path = f.path } },
      }
    end
    vim.fn.setqflist({}, " ", { title = "agentcode: " .. text.one_line(title), items = items })
    if require("agentcode.config").get().review.open_quickfix then
      vim.cmd.copen({ mods = { split = "botright" } })
      vim.cmd.wincmd("p")
    end
  end
  return buf
end

--- Opens the diff text of a session on another computer in a new tab:
--- `opts.turn` for one turn, `opts.since_start` for the whole session, else
--- the latest turn that changed files. `opts.disk` compares nothing of the
--- session and is not handled here.
---@param session agentcode.Session
---@param machine_id string
---@param opts {turn: table|nil, since_start: boolean|nil}
---@param cb fun(err: table|nil, view: table|nil)
function M.open_diff(session, machine_id, opts, cb)
  local review = require("agentcode.ui.review")
  local function fail(msg)
    notify(msg, vim.log.levels.WARN)
    cb({ message = msg }, nil)
  end
  local from, to, label
  if opts.since_start then
    from, to, label = "start", "now", "since the session began"
  else
    local turn = opts.turn
    if not turn then
      for i = #session.state.turns, 1, -1 do
        local t = session.state.turns[i]
        local c = t.usage and t.usage.changes
        if review.has_checkpoints(t) and (not c or (c.files or 0) > 0) then
          turn = t
          break
        end
      end
    end
    if not turn then
      return fail("no turn of this session has changes to show")
    end
    label = "Turn " .. tostring((turn.index or 0) + 1)
    if not review.has_checkpoints(turn) then
      local files = review.files_from_items(session, turn)
      if #files == 0 then
        return fail(label .. " has no checkpoints")
      end
      return M.show_tab(session, machine_id, label, files, cb)
    end
    from, to = turn.id, turn.id
  end
  client.call(
    "workspace/diff",
    { session_id = session.id, from = from, to = to },
    function(err, result)
      if err then
        return fail("could not diff: " .. tostring(err.message))
      end
      M.show_tab(session, machine_id, label, (result and result.files) or {}, cb)
    end
  )
end

--- Shows `files`' diff text in a new tab page and says why in one line.
---@param session agentcode.Session
---@param machine_id string
---@param label string
---@param files table[]
---@param cb fun(err: table|nil, view: table|nil)
function M.show_tab(session, machine_id, label, files, cb)
  local buf = M.show_files(session, label, files, false)
  vim.cmd.tabnew()
  local placeholder = api.nvim_get_current_buf()
  api.nvim_win_set_buf(0, buf)
  if placeholder ~= buf and api.nvim_buf_is_valid(placeholder) then
    pcall(api.nvim_buf_delete, placeholder, {})
  end
  notify(M.why(machine_id))
  cb(nil, { buf = buf, files = files })
end

return M
