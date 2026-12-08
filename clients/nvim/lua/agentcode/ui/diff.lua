-- `:AgentCode diff`: a file in Neovim's diff mode, in a new tab page, the
-- older version on the left in a read-only scratch buffer and the newer on
-- the right, so `:diffget` in the working file (or `:diffput` from the
-- left) takes back individual hunks.
--
--   (no argument)  before the latest turn that changed the file | working file
--   <turn>         before that turn | after it (both read-only)
--   --session      when the session began | working file
--   --disk         the file on disk | the buffer with unsaved changes
--
-- The server names checkpoints only as the sides of a diff: `fs/read` with
-- `at` gives the state after a turn, and the state before one is the newer
-- text with `workspace/diff`'s change undone (agentcode.patch.reverse).

local client = require("agentcode.client")
local patch = require("agentcode.patch")
local review = require("agentcode.ui.review")
local text = require("agentcode.text")

local api = vim.api

local M = {}

local function notify(msg, level)
  require("agentcode.text").notify(msg, level)
end

local NOT_FOUND = -32003

--- The lines of a file on disk; an empty list when it does not exist.
---@param path string
---@return string[]
function M.read_disk(path)
  if vim.fn.filereadable(path) == 0 then
    return {}
  end
  return patch.strip_cr(vim.fn.readfile(path))
end

--- `cb(err, lines)` with a file as `fs/read` returns it at a point. The
--- server refuses a path that did not exist then (invalid_params), so the
--- callers ask `workspace/diff` first whether the file was added or deleted.
---@param session agentcode.Session
---@param rel string
---@param at string|nil
---@param cb fun(err: table|nil, lines: string[]|nil)
function M.read_at(session, rel, at, cb)
  client.call("fs/read", { session_id = session.id, path = rel, at = at }, function(err, result)
    if err then
      if err.code == NOT_FOUND then
        return cb(nil, {})
      end
      return cb(err, nil)
    end
    if result.encoding ~= "utf8" then
      return cb({ message = rel .. " is not text" }, nil)
    end
    if result.truncated then
      return cb({ message = rel .. " is too large to compare here" }, nil)
    end
    cb(nil, patch.strip_cr(patch.lines(result.content)))
  end)
end

--- `cb(err, unified, file)` with the diff of one file between two points
--- and its FileDiff entry (nil when the file did not change).
local function diff_of(session, rel, from, to, cb)
  client.call("workspace/diff", {
    session_id = session.id,
    from = from,
    to = to,
    paths = { rel },
  }, function(err, result)
    if err then
      return cb(err, nil, nil)
    end
    for _, f in ipairs((result and result.files) or {}) do
      if f.path == rel or f.old_path == rel then
        if f.binary then
          return cb({ message = rel .. " is binary" }, nil, nil)
        end
        return cb(nil, f.unified or "", f)
      end
    end
    cb(nil, nil, nil)
  end)
end

--- The session's current copy of a turn, for its latest fields.
local function current_turn(session, turn)
  for _, t in ipairs(session.state.turns) do
    if t.id == turn.id then
      return t
    end
  end
  return turn
end

--- True for a turn a diff can start from: with checkpoints and not undone
--- by a revert (its change is no longer in the files).
local function usable(t)
  return review.has_checkpoints(t) and not t.rewound_at
end

--- `cb(turn|nil)`: the newest turn with checkpoints that changed `rel`.
local function last_turn_changing(session, rel, cb)
  local last = review.last[session.id]
  if last and usable(current_turn(session, last.turn)) then
    for _, f in ipairs(last.files) do
      if f.path == rel then
        return cb(current_turn(session, last.turn))
      end
    end
  end
  local candidates = {}
  for i = #session.state.turns, 1, -1 do
    local t = session.state.turns[i]
    local c = t.usage and t.usage.changes
    if usable(t) and not (c and (c.files or 0) == 0) then
      candidates[#candidates + 1] = t
    end
  end
  local i = 0
  local function next_candidate()
    i = i + 1
    local t = candidates[i]
    if not t then
      return cb(nil)
    end
    diff_of(session, rel, t.id, t.id, function(err, unified)
      if not err and unified and unified ~= "" then
        cb(t)
      else
        next_candidate()
      end
    end)
  end
  next_candidate()
end

--- The workspace-relative path of a buffer, or nil when it is outside.
---@param session agentcode.Session
---@param buf integer
---@return string|nil
function M.relative(session, buf)
  local root = review.root(session)
  if not root then
    return nil
  end
  local rel = require("agentcode.context").buffer_path(buf, root)
  if rel == "[No Name]" or rel:sub(1, 1) == "/" then
    return nil
  end
  return rel
end

--- The buffer named exactly `name`, compared as data (bufnr() would read
--- the name as a file pattern, where `?`, `{` and `,` match other names).
local function buffer_named(name)
  for _, b in ipairs(api.nvim_list_bufs()) do
    if api.nvim_buf_get_name(b) == name then
      return b
    end
  end
  return nil
end

--- A scratch buffer's name: the path from the server shown on one line.
local function scratch_name(prefix, rel)
  return prefix .. text.one_line(rel)
end
M.scratch_name = scratch_name

local function scratch(name, lines, filetype)
  local buf = api.nvim_create_buf(false, true)
  local ok = pcall(api.nvim_buf_set_name, buf, name)
  if not ok then
    -- Taken by an earlier view of the same file: replace that one.
    local old = buffer_named(name)
    if old and old ~= buf then
      pcall(api.nvim_buf_delete, old, { force = true })
    end
    pcall(api.nvim_buf_set_name, buf, name)
  end
  -- The other side's text comes from the server: it may hold anything,
  -- including a modeline, which must not take effect.
  vim.bo[buf].modeline = false
  api.nvim_buf_set_lines(buf, 0, -1, false, lines)
  vim.bo[buf].buftype = "nofile"
  vim.bo[buf].bufhidden = "wipe"
  vim.bo[buf].swapfile = false
  vim.bo[buf].modifiable = false
  if filetype then
    vim.bo[buf].filetype = filetype
  end
  return buf
end

--- Opens the two sides in a new tab page and turns diff mode on.
---@param right {path: string|nil, buf: integer|nil, name: string|nil, lines: string[]|nil, like: string|nil} `like`: a path for the filetype of a scratch side
---@param right {path: string|nil, buf: integer|nil, name: string|nil, lines: string[]|nil}
---@return {tab: integer, left: integer, right: integer}
function M.show(left, right)
  local ft = vim.filetype.match({ filename = right.path or right.like or right.name or "" })
  vim.cmd.tabnew()
  local tab = api.nvim_get_current_tabpage()
  local placeholder = api.nvim_get_current_buf()
  local right_buf
  if right.buf then
    right_buf = right.buf
    api.nvim_win_set_buf(0, right_buf)
  elseif right.path then
    right_buf = M.open_file(right.path)
  else
    right_buf = scratch(right.name, right.lines, ft)
    api.nvim_win_set_buf(0, right_buf)
  end
  if placeholder ~= right_buf and api.nvim_buf_is_valid(placeholder) then
    pcall(api.nvim_buf_delete, placeholder, {})
  end
  local right_win = api.nvim_get_current_win()
  vim.cmd.diffthis()
  vim.cmd.vnew({ mods = { split = "leftabove" } })
  local left_buf = scratch(left.name, left.lines, ft)
  local tmp = api.nvim_get_current_buf()
  api.nvim_win_set_buf(0, left_buf)
  if tmp ~= left_buf then
    pcall(api.nvim_buf_delete, tmp, { force = true })
  end
  vim.cmd.diffthis()
  api.nvim_set_current_win(right_win)
  return { tab = tab, left = left_buf, right = right_buf }
end

--- Shows the file at `path` in the current window, as `:edit` would, but
--- with the path passed as data: no Ex command line is ever built from it,
--- so a file name holding a newline, a `|` or a backtick stays a name.
---@param path string
---@return integer buf
function M.open_file(path)
  local buf = vim.fn.bufadd(path)
  vim.bo[buf].buflisted = true
  if not api.nvim_buf_is_loaded(buf) then
    -- Reads the file with the usual autocommands (filetype detection).
    vim.fn.bufload(buf)
  end
  api.nvim_win_set_buf(0, buf)
  return buf
end

--- Opens a diff view. `opts.turn` for one turn's change, `opts.since_start`
--- for the whole session's, `opts.disk` to compare an unsaved buffer with
--- its file; `opts.path` names the file (default: the current buffer's).
--- `cb(err, view)` once it is open.
---@param session agentcode.Session|nil
---@param opts {turn: table|nil, since_start: boolean|nil, disk: boolean|nil, path: string|nil}|nil
---@param cb fun(err: table|nil, view: table|nil)|nil
function M.open(session, opts, cb)
  opts = opts or {}
  cb = cb or function() end
  local function fail(msg)
    notify(msg, vim.log.levels.WARN)
    cb({ message = msg }, nil)
  end
  local buf = api.nvim_get_current_buf()
  if opts.path then
    local found = require("agentcode.reload").find_buffer(opts.path)
    if found then
      buf = found
    end
  end
  local path = opts.path or api.nvim_buf_get_name(buf)

  if opts.disk then
    if path == "" or vim.bo[buf].buftype ~= "" then
      return fail("the current buffer is not a file")
    end
    local view = M.show({
      name = scratch_name("agentcode://disk/", vim.fn.fnamemodify(path, ":.")),
      lines = M.read_disk(path),
    }, { buf = buf, path = path })
    return cb(nil, view)
  end

  if not session then
    return fail("no session")
  end
  if not opts.remote_checked then
    -- A session on another computer: its files are there; show the diff
    -- text the server gives instead of comparing with a file here.
    return require("agentcode.machines").resolve_session(session, function(machine_id)
      if machine_id then
        return require("agentcode.ui.remote").open_diff(session, machine_id, opts, cb)
      end
      M.open(session, vim.tbl_extend("force", opts, { remote_checked = true }), cb)
    end)
  end
  local rel = (opts.path and M.relative_path(session, opts.path)) or M.relative(session, buf)
  if not rel then
    -- Not a workspace file: offer the files the last turn changed.
    local last = review.last[session.id]
    if not last or #last.files == 0 then
      return fail("open a file of the session's workspace first")
    end
    require("agentcode.pickers").select(last.files, {
      prompt = "agentcode: diff which file",
      format_item = function(f)
        return string.format("%s +%d -%d", f.path, f.added or 0, f.removed or 0)
      end,
    }, function(f)
      if f then
        M.open(session, vim.tbl_extend("force", opts, { path = review.abs(session, f.path) }), cb)
      end
    end)
    return
  end
  local abs = review.abs(session, rel)
  local label

  local function working(left_lines, tag)
    M.show(
      { name = scratch_name("agentcode://" .. tag .. "/", rel), lines = left_lines },
      { path = abs }
    )
    cb(nil, { rel = rel })
  end

  if opts.since_start then
    -- A file the session created did not exist at the start; fs/read
    -- refuses a missing path (invalid_params), so ask the diff first.
    return diff_of(session, rel, "start", "now", function(derr, _, f)
      if not derr and f and f.change == "added" then
        return working({}, "start")
      end
      M.read_at(session, rel, "start", function(err, lines)
        if err then
          return fail(
            "could not read " .. rel .. " at the session's start: " .. tostring(err.message)
          )
        end
        working(lines, "start")
      end)
    end)
  end

  if opts.turn then
    local turn = opts.turn
    label = "turn" .. tostring((turn.index or 0) + 1)
    if not review.has_checkpoints(turn) then
      return fail("Turn " .. tostring((turn.index or 0) + 1) .. " has no checkpoints")
    end
    return diff_of(session, rel, turn.id, turn.id, function(derr, unified, f)
      if derr then
        return fail("could not diff " .. rel .. ": " .. tostring(derr.message))
      end
      if not unified or unified == "" then
        return fail("Turn " .. tostring((turn.index or 0) + 1) .. " did not change " .. rel)
      end
      local function with_after(after)
        local before, perr = patch.reverse(after, unified)
        if not before then
          return fail("could not rebuild " .. rel .. " before the turn: " .. tostring(perr))
        end
        local view = M.show(
          { name = scratch_name("agentcode://" .. label .. "-before/", rel), lines = before },
          {
            name = scratch_name("agentcode://" .. label .. "-after/", rel),
            lines = after,
            like = rel,
          }
        )
        cb(nil, view)
      end
      if f and f.change == "deleted" then
        -- Nothing to read after the turn: the turn deleted it.
        return with_after({})
      end
      M.read_at(session, rel, turn.id, function(err, after)
        if err then
          return fail("could not read " .. rel .. ": " .. tostring(err.message))
        end
        with_after(after)
      end)
    end)
  end

  last_turn_changing(session, rel, function(turn)
    if not turn then
      return fail("no turn of this session changed " .. rel)
    end
    diff_of(session, rel, turn.id, "now", function(err, unified)
      if err then
        return fail("could not diff " .. rel .. ": " .. tostring(err.message))
      end
      local before, perr = patch.reverse(M.read_disk(abs), unified or "")
      if not before then
        return fail("could not rebuild " .. rel .. " before the turn: " .. tostring(perr))
      end
      working(before, "before-turn" .. tostring((turn.index or 0) + 1))
    end)
  end)
end

--- The workspace-relative path of an absolute path, or nil.
---@param session agentcode.Session
---@param path string
---@return string|nil
function M.relative_path(session, path)
  local root = review.root(session)
  if not root then
    return nil
  end
  local plain = { expand_env = false }
  root = vim.fs.normalize(root, plain)
  local real = (vim.uv or vim.loop).fs_realpath(path) or path
  for _, p in ipairs({ vim.fs.normalize(path, plain), vim.fs.normalize(real, plain) }) do
    if p:sub(1, #root + 1) == root .. "/" then
      return p:sub(#root + 2)
    end
  end
  return nil
end

return M
