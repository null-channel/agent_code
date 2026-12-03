-- agentcode.nvim: the Neovim client for the agentcode server.
-- Governed by docs/clients.md section 2. Public API:
--
--   require("agentcode").setup({ bridge = { cmd = {...} }, server = nil,
--     default_agent = nil, panel = { position = "right", width = 0.4 } })
--   require("agentcode").statusline()      -- "agent · working · 12% · $0.31"
--   require("agentcode").toggle() / open() / close()
--   require("agentcode").new(agent?) / ask(text?, {line1, line2}?) / stop()
--   require("agentcode").respond() / pick_session() / pick_agent() / connect(server?)
--   require("agentcode").sessions.create({ agent = "..." }, function(err, s)
--     s:send("review the staged diff")
--     s:on("turn.completed", function(turn) ... end)
--   end)
--   require("agentcode").current()        -- the current session object

local client = require("agentcode.client")
local config = require("agentcode.config")

local M = {}

---@type agentcode.Config
M.config = config.values

local function notify(msg, level)
  vim.notify("agentcode: " .. msg, level or vim.log.levels.INFO)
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
  -- keys), also one opened from a script through `sessions.create`.
  table.insert(require("agentcode.sessions").listeners, function(s)
    u.session.get(s)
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
end

--- The statusline component: agent, state, context share and session cost.
---@return string
function M.statusline()
  return require("agentcode.statusline").statusline()
end

M.sessions = {
  --- Creates a session for the current project and opens it.
  ---@param opts {agent: string|nil, title: string|nil}|nil
  ---@param cb fun(err: table|nil, session: agentcode.Session|nil)|nil
  create = function(opts, cb)
    wire()
    require("agentcode.sessions").create(opts, cb)
  end,
  --- Opens a session by id.
  open = function(id, cb)
    wire()
    require("agentcode.sessions").open(id, cb)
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

--- Starts a session in the current project and shows it.
---@param agent string|nil
---@param cb fun(err: table|nil, session: agentcode.Session|nil)|nil
function M.new(agent, cb)
  wire()
  require("agentcode.sessions").create({ agent = agent }, function(err, s)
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

--- The root a selection's path is made relative to: the session's workspace
--- when the file is in it, else the session's project root when the file is
--- there (a worktree session asked about the main checkout: a path relative
--- to the project names the same file in the worktree). Nil when the file is
--- in neither (the path stays absolute).
local function selection_root(session, buf)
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

--- Sends a prompt. With `range` ({line1, line2} of the current buffer) the
--- lines go along as a selection block. Without text the prompt window
--- opens (with the selection attached) for the rest of the prompt.
---@param text string|nil
---@param range integer[]|nil
function M.ask(text, range)
  wire()
  local buf = vim.api.nvim_get_current_buf()
  with_session(function(session)
    local u = ui()
    if range and buf ~= u.prompt.buf then
      u.prompt.attach(
        require("agentcode.context").selection(
          buf,
          range[1],
          range[2],
          selection_root(session, buf)
        )
      )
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
function M.pick_session()
  wire()
  require("agentcode.sessions").pick(function(s)
    ui().panel.open(s)
  end)
end

--- Picks the agent for new sessions.
function M.pick_agent()
  wire()
  require("agentcode.sessions").pick_agent(function(id)
    config.values.default_agent = id
    notify("new sessions use " .. id)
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
  require("agentcode.sessions")._reset()
  client._reset()
end

return M
