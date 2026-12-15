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
  require("agentcode.text").notify(msg, level)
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
    if require("agentcode.machines").is_unavailable(err) then
      -- Its computer is not connected: the session is shown as such and
      -- loads by itself when the computer is back.
      err = nil
    end
    if cb then
      cb(err, not err and s or nil)
    end
  end)
end

--- Calls `cb(agent_id)` with the agent to use: the given one, the configured
--- default, the only available agent, or one the user picks.
---@param agent string|nil
---@param cb fun(agent: string)
---@param project_id string|nil the agents as this project sees them
---@param machine_id string|nil the agents of this machine (without a project there)
function M.resolve_agent(agent, cb, project_id, machine_id)
  agent = agent or config.get().default_agent
  if agent and agent ~= "" then
    cb(agent)
    return
  end
  M.pick_agent(cb, project_id, machine_id)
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

local ORIGIN = {
  built_in = "built in",
  user = "your config",
  project = "this project's .agentcode/",
}

--- Where an agent comes from, for a picker: "built in", "your config", or
--- for one this project's own files define, a marked "this project's
--- .agentcode/".
---@param agent table an AgentInfo
---@return string
function M.origin_label(agent)
  local o = agent.origin
  if o == nil then
    return "origin not given"
  end
  return ORIGIN[o] or tostring(o)
end

--- One line for an agent in a picker. An agent from the project's own
--- files starts with a mark.
---@param a table an AgentInfo
---@return string
function M.describe_agent(a)
  return (a.origin == "project" and "[project] " or "")
    .. tostring(a.name or a.id)
    .. " ("
    .. tostring(a.id)
    .. ") · "
    .. M.origin_label(a)
    .. (a.availability ~= "available" and " [not checked yet]" or "")
    .. (a.description and (" — " .. a.description) or "")
end

--- Lets the user pick an available agent with vim.ui.select. With
--- `project_id` the list is the one that project sees: a trusted project's
--- own agents are in it (and take the place of one with the same id).
--- With `machine_id` (and no project) the list is that machine's.
---@param cb fun(agent: string)
---@param project_id string|nil
---@param machine_id string|nil
function M.pick_agent(cb, project_id, machine_id)
  local params = project_id and { project_id = project_id }
    or (machine_id and { machine_id = machine_id })
    or nil
  client.call("agent/list", params, function(err, result)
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
      format_item = M.describe_agent,
    }, function(choice)
      if choice then
        cb(choice.id)
      end
    end)
  end)
end

--- Creates a session in `project` with `agent` and opens it.
---@param project table
---@param agent string
---@param opts {title: string|nil}
---@param cb fun(err: table|nil, session: agentcode.Session|nil)
function M.create_in(project, agent, opts, cb)
  client.call("session/create", {
    project_id = project.id,
    agent_id = agent,
    title = opts.title,
    idempotency_key = session_mod.idempotency_key(),
  }, function(err, result)
    if err or not (result and result.session) then
      local function fail(message)
        notify(
          message or ("could not create a session: " .. tostring(err and err.message)),
          vim.log.levels.ERROR
        )
        cb(err or { message = "no session" }, nil)
      end
      require("agentcode.trust").explain_create(err, project.id, agent, fail)
      return
    end
    M.open(result.session.id, cb)
  end)
end

--- Creates a session for the current working directory's project and opens
--- it. `opts.agent` picks the agent. `opts.on` names another computer (a
--- machine's name or id): the session starts in the repository's checkout
--- there, cloned first when it has none (agentcode.run_on).
---@param opts {agent: string|nil, title: string|nil, on: string|nil}|nil
---@param cb fun(err: table|nil, session: agentcode.Session|nil)|nil
function M.create(opts, cb)
  opts = opts or {}
  cb = cb or function() end
  if opts.on and opts.on ~= "" then
    require("agentcode.run_on").create(opts, cb)
    return
  end
  projects.ensure(nil, function(perr, project)
    if perr or not project then
      notify(
        "no project for " .. vim.fn.getcwd() .. ": " .. tostring(perr and perr.message),
        vim.log.levels.ERROR
      )
      cb(perr or { message = "no project" }, nil)
      return
    end
    M.resolve_agent(opts.agent, function(agent)
      M.create_in(project, agent, opts, cb)
    end, project.id)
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
    -- With machines, their sessions come after this server's: page on.
    local pages = require("agentcode.machines").any() and 10 or 1
    feed.list_pages({
      limit = opts.limit or 200,
      include_archived = opts.archived or nil,
      project_id = opts.project_id,
    }, function(err, items)
      if err then
        cb(err, nil)
        return
      end
      for _, s in ipairs(items or {}) do
        feed.put(s)
      end
      cb(
        nil,
        feed.list(function(s)
          return (opts.archived or s.archived ~= true)
            and (not opts.project_id or s.project_id == opts.project_id)
        end)
      )
    end, pages)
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
    "%s %-7s %s · %s%s%s%s",
    STATUS_MARK[status] or "?",
    tostring(status or "?"),
    s.title or s.id,
    s.agent_id or "?",
    M.where(s),
    s.archived and " · archived" or "",
    s.id == M.current_id and " · current" or ""
  )
end

--- " · on <computer>" for a session on another computer (" · on <computer>,
--- not connected" when it cannot be reached now); empty for one here.
---@param s table a SessionSummary or a held session
---@return string
function M.where(s)
  local machines = require("agentcode.machines")
  local id = machines.of_session(s)
  if not id then
    return ""
  end
  return " · on " .. machines.name(id) .. (machines.connected(id) and "" or ", not connected")
end

--- Picks from the five most recently updated sessions. The all and manage
--- pickers include the full list with archived sessions.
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
    -- Limit after merging the feed and all computers, in activity order.
    local shown = opts.archived and items or vim.list_slice(items, 1, 5)
    require("agentcode.pickers").select(shown, {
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

-- A machine that is connected again: its sessions held here that could not
-- load (or lost their sync with it) subscribe again.
table.insert(require("agentcode.machines").listeners, function(m)
  if m.status ~= "connected" then
    return
  end
  local machines = require("agentcode.machines")
  for _, s in pairs(M.by_id) do
    local waiting = s.unavailable == m.id
      or (s.state.sync ~= "synced" and machines.of_session(s) == m.id)
    if waiting then
      s:subscribe()
    end
  end
end)

--- For tests.
function M._reset()
  M.by_id = {}
  M.current_id = nil
  projects.cache = {}
  projects.by_id = {}
  require("agentcode.feed")._reset()
  require("agentcode.machines")._reset()
end

return M
