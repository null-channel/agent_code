-- The sessions this editor holds, and the current one (where prompts go).

local client = require("agentcode.client")
local config = require("agentcode.config")
local projects = require("agentcode.projects")
local session_mod = require("agentcode.session")

local M = {}

M.by_id = {} ---@type table<string, agentcode.Session>
M.current_id = nil ---@type string|nil
M.listeners = {} ---@type fun(session: agentcode.Session)[] called when a session opens

local function notify(msg, level)
  vim.notify("agentcode: " .. msg, level or vim.log.levels.INFO)
end

---@return agentcode.Session|nil
function M.current()
  return M.current_id and M.by_id[M.current_id] or nil
end

---@param session agentcode.Session
function M.set_current(session)
  M.current_id = session and session.id or nil
  pcall(vim.cmd.redrawstatus)
end

--- Opens a session by id: subscribes once and makes it current. `cb(err,
--- session)` runs when the first subscribe result is applied.
---@param id string
---@param cb fun(err: table|nil, session: agentcode.Session|nil)|nil
function M.open(id, cb)
  local s = M.by_id[id]
  if s then
    M.set_current(s)
    if cb then
      cb(nil, s)
    end
    return
  end
  s = session_mod.new(id)
  M.by_id[id] = s
  s:on("gone", function()
    M.by_id[id] = nil
    client.unregister(id)
    if M.current_id == id then
      M.current_id = nil
    end
  end)
  M.set_current(s)
  for _, fn in ipairs(M.listeners) do
    pcall(fn, s)
  end
  s:subscribe(nil, function(err)
    if cb then
      cb(err, not err and s or nil)
    end
  end)
end

--- Calls `cb(agent_id)` with the agent to use: the given one, the configured
--- default, the only available agent, or one the user picks.
---@param agent string|nil
---@param cb fun(agent: string)
function M.resolve_agent(agent, cb)
  agent = agent or config.get().default_agent
  if agent and agent ~= "" then
    cb(agent)
    return
  end
  M.pick_agent(cb)
end

--- True for an agent a session can be started with: one that is available,
--- or one the server has not probed yet (`unknown`, the state right after
--- the daemon starts). Agents known to be missing, signed out or failing are
--- left out.
---@param agent table an AgentInfo
---@return boolean
function M.selectable(agent)
  return agent.availability == "available" or agent.availability == "unknown"
end

--- Lets the user pick an available agent with vim.ui.select.
---@param cb fun(agent: string)
function M.pick_agent(cb)
  client.call("agent/list", nil, function(err, result)
    if err then
      notify("could not list agents: " .. tostring(err.message), vim.log.levels.ERROR)
      return
    end
    local agents = {}
    for _, a in ipairs((result and result.agents) or {}) do
      if M.selectable(a) then
        agents[#agents + 1] = a
      end
    end
    if #agents == 0 then
      notify("no agent is available; see `agentcode doctor`", vim.log.levels.WARN)
      return
    end
    if #agents == 1 then
      cb(agents[1].id)
      return
    end
    require("agentcode.pickers").select(agents, {
      prompt = "agentcode: agent",
      format_item = function(a)
        return tostring(a.name or a.id)
          .. " ("
          .. a.id
          .. ")"
          .. (a.availability ~= "available" and " [not checked yet]" or "")
          .. (a.description and (" — " .. a.description) or "")
      end,
    }, function(choice)
      if choice then
        cb(choice.id)
      end
    end)
  end)
end

--- Creates a session for the current working directory's project and opens
--- it. `opts.agent` picks the agent.
---@param opts {agent: string|nil, title: string|nil}|nil
---@param cb fun(err: table|nil, session: agentcode.Session|nil)|nil
function M.create(opts, cb)
  opts = opts or {}
  cb = cb or function() end
  M.resolve_agent(opts.agent, function(agent)
    projects.ensure(nil, function(perr, project)
      if perr or not project then
        notify(
          "no project for " .. vim.fn.getcwd() .. ": " .. tostring(perr and perr.message),
          vim.log.levels.ERROR
        )
        cb(perr or { message = "no project" }, nil)
        return
      end
      client.call("session/create", {
        project_id = project.id,
        agent_id = agent,
        title = opts.title,
        idempotency_key = session_mod.idempotency_key(),
      }, function(err, result)
        if err or not (result and result.session) then
          notify(
            "could not create a session: " .. tostring(err and err.message),
            vim.log.levels.ERROR
          )
          cb(err or { message = "no session" }, nil)
          return
        end
        M.open(result.session.id, cb)
      end)
    end)
  end)
end

--- Calls `cb(err, summaries)` with the server's sessions, newest activity
--- first, kept live by the server-wide feed. `opts.archived` includes
--- archived ones; `opts.project_id` keeps one project's.
---@param opts {archived: boolean|nil, project_id: string|nil, limit: integer|nil}|nil
---@param cb fun(err: table|nil, sessions: table[]|nil)
function M.list(opts, cb)
  opts = opts or {}
  local feed = require("agentcode.feed")
  feed.start(function()
    client.call("session/list", {
      limit = opts.limit or 200,
      include_archived = opts.archived or nil,
      project_id = opts.project_id,
    }, function(err, result)
      if err then
        cb(err, nil)
        return
      end
      for _, s in ipairs((result and result.items) or {}) do
        feed.put(s)
      end
      cb(
        nil,
        feed.list(function(s)
          return (opts.archived or s.archived ~= true)
            and (not opts.project_id or s.project_id == opts.project_id)
        end)
      )
    end)
  end)
end

local STATUS_MARK = {
  running = "●",
  waiting = "◐",
  error = "✗",
  idle = "○",
  closed = "·",
}

--- One line for a session in a picker.
---@param s table a SessionSummary
---@return string
function M.describe(s)
  local held = M.by_id[s.id]
  local status = s.status
  if held and held.state.session and held.state.session.status then
    -- A subscribed session's own feed is the freshest.
    status = held.state.session.status
  end
  return string.format(
    "%s %-7s %s · %s%s%s",
    STATUS_MARK[status] or "?",
    tostring(status or "?"),
    s.title or s.id,
    s.agent_id or "?",
    s.archived and " · archived" or "",
    s.id == M.current_id and " · current" or ""
  )
end

--- Lists sessions (newest activity first) and lets the user pick one.
--- `opts.archived` includes archived sessions; `opts.prompt` titles the picker.
---@param cb fun(session: agentcode.Session)|nil
---@param opts {archived: boolean|nil, prompt: string|nil, summary: fun(s: table)|nil}|nil
function M.pick(cb, opts)
  opts = opts or {}
  M.list({ archived = opts.archived }, function(err, items)
    if err then
      notify("could not list sessions: " .. tostring(err.message), vim.log.levels.ERROR)
      return
    end
    if not items or #items == 0 then
      notify("no sessions yet; start one with :AgentCode new")
      return
    end
    require("agentcode.pickers").select(items, {
      prompt = opts.prompt or "agentcode: session",
      format_item = M.describe,
      kind = "agentcode.session",
    }, function(choice)
      if not choice then
        return
      end
      if opts.summary then
        opts.summary(choice)
        return
      end
      M.open(choice.id, function(oerr, s)
        if not oerr and s and cb then
          cb(s)
        end
      end)
    end)
  end)
end

--- Forgets a session held here (after it was deleted).
---@param id string
function M.forget(id)
  local s = M.by_id[id]
  if s then
    s:unsubscribe()
  end
  M.by_id[id] = nil
  client.unregister(id)
  if M.current_id == id then
    M.current_id = nil
  end
  pcall(vim.cmd.redrawstatus)
end

--- For tests.
function M._reset()
  M.by_id = {}
  M.current_id = nil
  projects.cache = {}
  require("agentcode.feed")._reset()
end

return M
