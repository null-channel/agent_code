-- agentcode.nvim: the Neovim client for the agentcode server.
-- Governed by docs/clients.md section 2; the full interface is in
-- doc/agentcode.txt (:h agentcode-lua). In short:
--
--   local ac = require("agentcode")
--   ac.setup({ default_agent = "codex", panel = { position = "right", width = 0.4 } })
--   ac.statusline()                 -- "codex · gpt-5.5 · working · 12％ · $0.31"
--   local s = ac.sessions.create({ agent = "reviewer" })
--   s:send("review the staged diff")
--   s:on("turn.completed", function(turn) ... end)
--   ac.current()                    -- the current session object

local client = require("agentcode.client")
local config = require("agentcode.config")

local M = {}

---@type agentcode.Config
M.config = config.values

local function notify(msg, level)
  require("agentcode.text").notify(msg, level)
end

local function ui()
  return {
    panel = require("agentcode.ui.panel"),
    prompt = require("agentcode.ui.prompt"),
    requests = require("agentcode.ui.requests"),
    session = require("agentcode.ui.session"),
  }
end

local wired = false

--- Connects the UI modules to each other. Idempotent.
local function wire()
  if wired then
    return
  end
  wired = true
  -- Listens for project.changed on the server feed.
  require("agentcode.trust")
  -- Lists the other computers the server relays, on every connection.
  local machines = require("agentcode.machines")
  local u = ui()
  u.session.hooks.on_flush = u.requests.update_keys
  u.session.hooks.on_request_opened = u.requests.on_request_opened
  u.session.hooks.on_create = function(view)
    local keys = config.get().keys
    local function map(lhs, fn, desc)
      if lhs then
        vim.keymap.set(
          "n",
          lhs,
          fn,
          { buffer = view.buf, silent = true, desc = "agentcode: " .. desc }
        )
      end
    end
    map(keys.stop, function()
      view.session:interrupt()
    end, "stop the running turn")
    map(keys.older, function()
      view.session:load_older(nil)
    end, "load older items")
  end
  -- Every open session gets its view (and so its request notifications and
  -- keys), its User autocommands and review after turns, also one opened
  -- from a script through `sessions.create`.
  table.insert(require("agentcode.sessions").listeners, function(s)
    u.session.get(s)
    require("agentcode.events").attach(s)
    require("agentcode.ui.review").attach(s)
    require("agentcode.push").attach(s)
  end)
  -- A computer connected, lost or removed: headers and the statusline say so.
  table.insert(machines.listeners, function()
    for _, view in pairs(u.session.views) do
      view:schedule()
    end
  end)
  client.on("status", function()
    for _, view in pairs(u.session.views) do
      view:schedule()
    end
    pcall(vim.cmd.redrawstatus)
  end)
  local group = vim.api.nvim_create_augroup("agentcode", { clear = true })
  vim.api.nvim_create_autocmd("VimLeavePre", {
    group = group,
    callback = function()
      client.stop()
    end,
  })
end

--- Configures the plugin. Can be called again to change settings.
---@param opts table|nil
function M.setup(opts)
  config.set(opts)
  M.config = config.values
  wire()
  require("agentcode.startup").schedule()
end

--- The statusline component: agent, state, context share and session cost.
--- Safe to embed in any statusline (see :h agentcode-statusline).
---@param opts {format: "safe"|"escaped"|"plain"|nil}|nil
---@return string
function M.statusline(opts)
  return require("agentcode.statusline").statusline(opts)
end

M.sessions = {
  --- Creates a session for the current project and opens it (without
  --- showing it). Returns a handle at once; calls on it wait for the
  --- session. `cb(err, session)` runs when it exists.
  --- `opts.on` names another computer to run it on.
  ---@param opts {agent: string|nil, title: string|nil, on: string|nil}|nil
  ---@param cb fun(err: table|nil, session: agentcode.Session|nil)|nil
  ---@return agentcode.Handle
  create = function(opts, cb)
    wire()
    local h = require("agentcode.handle").new()
    require("agentcode.sessions").create(opts, function(err, s)
      h:resolve(err, s)
      if cb then
        cb(err, s)
      end
    end)
    return h
  end,
  --- Opens a session by id (subscribes; does not show it).
  ---@param id string
  ---@param cb fun(err: table|nil, session: agentcode.Session|nil)|nil
  open = function(id, cb)
    wire()
    require("agentcode.sessions").open(id, cb)
  end,
  --- `cb(err, summaries)` with the server's sessions, newest first.
  ---@param opts {archived: boolean|nil, project_id: string|nil}|nil
  ---@param cb fun(err: table|nil, sessions: table[]|nil)
  list = function(opts, cb)
    wire()
    require("agentcode.sessions").list(opts, cb)
  end,
}

--- The current session object, or nil.
---@return agentcode.Session|nil
function M.current()
  return require("agentcode.sessions").current()
end

function M.toggle()
  wire()
  ui().panel.toggle()
end

function M.open()
  wire()
  ui().panel.open()
end

function M.close()
  ui().panel.close()
end

--- Opens a session by id and shows it in the panel.
---@param id string
---@param cb fun(err: table|nil, session: agentcode.Session|nil)|nil
function M.open_session(id, cb)
  wire()
  require("agentcode.sessions").open(id, function(err, s)
    if not err and s then
      ui().panel.open(s)
    end
    if cb then
      cb(err, s)
    end
  end)
end

--- Starts a session in the current project and shows it. `opts.on` names
--- another computer to run it on (`:AgentCode new on=<computer>`).
---@param agent string|nil
---@param cb fun(err: table|nil, session: agentcode.Session|nil)|nil
---@param opts {on: string|nil}|nil
function M.new(agent, cb, opts)
  wire()
  opts = opts or {}
  require("agentcode.sessions").create({ agent = agent, on = opts.on }, function(err, s)
    if not err and s then
      ui().panel.open(s)
    end
    if cb then
      cb(err, s)
    end
  end)
end

--- Runs `fn(session)` with the current session, creating one first when
--- there is none.
local function with_session(fn)
  local s = M.current()
  if s then
    fn(s)
    return
  end
  M.new(nil, function(err, created)
    if not err and created then
      fn(created)
    end
  end)
end

--- Runs `fn(session)` with the current session, or says there is none.
local function need_session(fn)
  wire()
  local s = M.current()
  if not s then
    notify("no session; start one with :AgentCode new or pick one with :AgentCode sessions")
    return
  end
  fn(s)
end

--- The root a path in the editor is made relative to: the session's
--- workspace when the file is in it, else the session's project root when
--- the file is there (a worktree session asked about the main checkout: a
--- path relative to the project names the same file in the worktree). Nil
--- when the file is in neither (the path stays absolute).
local function selection_root(session, buf)
  if session and require("agentcode.machines").of_session(session) then
    -- On another computer: a file here is not one of its files, whatever
    -- its path (the text still goes along, under its path here).
    return nil
  end
  local info = session and session.state.session or {}
  local roots = {}
  if info.workspace and info.workspace.path then
    roots[#roots + 1] = info.workspace.path
  end
  for _, p in pairs(require("agentcode.projects").cache) do
    if type(p) == "table" and p.id == info.project_id and p.root then
      roots[#roots + 1] = p.root
      break
    end
  end
  local context = require("agentcode.context")
  for _, root in ipairs(roots) do
    if context.buffer_path(buf, root):sub(1, 1) ~= "/" then
      return root
    end
  end
  return nil
end
M._selection_root = selection_root

--- Sends a prompt. With `range` ({line1, line2} of the current buffer) the
--- lines go along as a selection block; `opts.diagnostics` attaches the
--- buffer's diagnostics and `opts.quickfix` the quickfix list. Without text
--- the prompt window opens with the attachments shown, for the rest of the
--- prompt.
---@param text string|nil
---@param range integer[]|nil
---@param opts {diagnostics: boolean|nil, quickfix: boolean|nil}|nil
function M.ask(text, range, opts)
  wire()
  opts = opts or {}
  local buf = vim.api.nvim_get_current_buf()
  with_session(function(session)
    local u = ui()
    local context = require("agentcode.context")
    if buf ~= u.prompt.buf then
      local root = selection_root(session, buf)
      if range then
        u.prompt.attach(context.selection(buf, range[1], range[2], root))
      end
      if opts.diagnostics then
        local block = context.diagnostics(buf, root)
        if block then
          u.prompt.attach(block)
        else
          notify("the buffer has no diagnostics")
        end
      end
    end
    local elsewhere = require("agentcode.machines").of_session(session)
    if opts.quickfix and elsewhere then
      notify(
        "the quickfix list names files on this computer; the session runs on "
          .. require("agentcode.machines").name(elsewhere)
          .. ", so they are not attached"
      )
    elseif opts.quickfix then
      local blocks = context.quickfix(selection_root(session, buf))
      if #blocks == 0 then
        notify("the quickfix list is empty")
      end
      for _, b in ipairs(blocks) do
        u.prompt.attach(b)
      end
    end
    if text and vim.trim(text) ~= "" then
      u.prompt.send(text)
      if not u.panel.is_open() then
        u.panel.open(session)
      end
    else
      u.panel.open(session)
    end
  end)
end

--- Interrupts the current session's running turn.
function M.stop()
  local s = M.current()
  if not s then
    notify("no session")
    return
  end
  s:interrupt()
end

--- Answers an open request: the current session's, else any session's.
function M.respond()
  wire()
  local sessions = require("agentcode.sessions")
  local candidates = {}
  local cur = sessions.current()
  if cur then
    candidates[1] = cur
  end
  for _, s in pairs(sessions.by_id) do
    if s ~= cur then
      candidates[#candidates + 1] = s
    end
  end
  for _, s in ipairs(candidates) do
    if #s.state:open_requests() > 0 then
      ui().requests.respond(s)
      return
    end
  end
  notify("no open request")
end

--- Picks a session and shows it.
---@param opts {archived: boolean|nil}|nil
function M.pick_session(opts)
  wire()
  require("agentcode.sessions").pick(function(s)
    ui().panel.open(s)
  end, opts)
end

--- Picks a session, then what to do with it (open, rename, archive,
--- delete, fork).
function M.manage_sessions()
  wire()
  require("agentcode.manage").manage()
end

--- Picks the agent for new sessions.
function M.pick_agent()
  wire()
  -- The agents as the current project sees them, when the server knows
  -- the project (it is not added for this).
  require("agentcode.projects").lookup(nil, function(_, project)
    require("agentcode.sessions").pick_agent(function(id)
      config.values.default_agent = id
      notify("new sessions use " .. id)
    end, project and project.id or nil)
  end)
end

--- `:AgentCode trust`: shows what trusting the current project would load,
--- asks (No by default), and trusts it only if nothing changed meanwhile.
---@param cb fun(err: table|nil)|nil
function M.trust(cb)
  wire()
  require("agentcode.trust.commands").trust(cb)
end

--- `:AgentCode untrust`: asks, then withdraws trust in the current project.
---@param cb fun(err: table|nil)|nil
function M.untrust(cb)
  wire()
  require("agentcode.trust.commands").untrust(cb)
end

--- `:AgentCode project`: the current project's trust and what trusting it
--- would load; asks nothing.
---@param cb fun(err: table|nil)|nil
function M.project(cb)
  wire()
  require("agentcode.trust.commands").project(cb)
end

--- Sets the current session's model, effort, permission mode or a
--- driver-defined option; asks among the offered values when `value` is nil.
---@param key "model"|"effort"|"permission_mode"|string
---@param value any
---@param cb fun(err: table|nil, result: table|nil)|nil
function M.set_config(key, value, cb)
  wire()
  require("agentcode.switch").switch(M.current(), key, value, cb)
end

--- Opens the diff view (see :h :AgentCode-diff).
---@param opts {turn: string|table|nil, since_start: boolean|nil, disk: boolean|nil, path: string|nil}|nil
---@param cb fun(err: table|nil, view: table|nil)|nil
function M.diff(opts, cb)
  wire()
  opts = vim.deepcopy(opts or {})
  local s = M.current()
  if type(opts.turn) == "string" or type(opts.turn) == "number" then
    local turn = s and require("agentcode.ui.review").resolve_turn(s, tostring(opts.turn))
    if not turn then
      notify("no turn " .. tostring(opts.turn), vim.log.levels.WARN)
      return
    end
    opts.turn = turn
  end
  require("agentcode.ui.diff").open(s, opts, cb)
end

--- Reverts files to before a turn (a number, an id, or nil to pick one),
--- after showing what will change and asking.
---@param turn string|table|nil
---@param cb fun(err: table|nil, result: table|nil)|nil
function M.revert(turn, cb)
  need_session(function(s)
    local review = require("agentcode.ui.review")
    if type(turn) == "string" or type(turn) == "number" then
      local t = review.resolve_turn(s, tostring(turn))
      if not t then
        notify("no turn " .. tostring(turn), vim.log.levels.WARN)
        return
      end
      turn = t
    end
    review.revert(s, turn, cb)
  end)
end

--- Opens the usage window. `since` is "7d", "30d" or "all".
---@param since string|nil
function M.usage(since)
  wire()
  require("agentcode.ui.usage").open(since)
end

--- Renames the current session (asks for the title when nil).
---@param title string|nil
function M.rename(title)
  need_session(function(s)
    require("agentcode.manage").rename(s.id, title)
  end)
end

--- Forks the current session after a turn (a number or id; asks when nil).
---@param turn string|nil
---@param cb fun(err: table|nil, forked: agentcode.Session|nil)|nil
function M.fork(turn, cb)
  need_session(function(s)
    local t = turn and require("agentcode.ui.review").resolve_turn(s, tostring(turn))
    if turn and not t then
      notify("no turn " .. tostring(turn), vim.log.levels.WARN)
      return
    end
    require("agentcode.manage").fork(s, t, cb)
  end)
end

--- Restarts the bridge, with `--server <server>` when given ("local" or
--- nothing for the local server). Open sessions resubscribe.
---@param server string|nil
function M.connect(server)
  wire()
  if server == "local" or server == "" then
    server = nil
  end
  config.values.server = server
  require("agentcode.projects").cache = {}
  require("agentcode.projects").by_id = {}
  require("agentcode.machines")._reset()
  require("agentcode.trust").by_id = {}
  client.restart()
end

--- For tests: stop the bridge, forget sessions and close the panel.
function M._reset()
  local u = ui()
  pcall(u.panel.close)
  for _, view in pairs(u.session.views) do
    view:dispose()
    pcall(vim.api.nvim_buf_delete, view.buf, { force = true })
  end
  u.session.views = {}
  u.session.by_buf = {}
  u.prompt._reset()
  require("agentcode.ui.review").last = {}
  require("agentcode.trust")._reset()
  require("agentcode.sessions")._reset()
  client._reset()
end

return M
