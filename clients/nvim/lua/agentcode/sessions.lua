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
    vim.ui.select(agents, {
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

--- Lists sessions (newest activity first) and lets the user pick one.
---@param cb fun(session: agentcode.Session)|nil
function M.pick(cb)
  client.call("session/list", { limit = 100 }, function(err, result)
    if err then
      notify("could not list sessions: " .. tostring(err.message), vim.log.levels.ERROR)
      return
    end
    local items = (result and result.items) or {}
    if #items == 0 then
      notify("no sessions yet; start one with :AgentCode new")
      return
    end
    vim.ui.select(items, {
      prompt = "agentcode: session",
      format_item = function(s)
        return string.format("%s · %s · %s", s.title or s.id, s.agent_id or "?", s.status or "?")
      end,
    }, function(choice)
      if choice then
        M.open(choice.id, function(oerr, s)
          if not oerr and s and cb then
            cb(s)
          end
        end)
      end
    end)
  end)
end

--- For tests.
function M._reset()
  M.by_id = {}
  M.current_id = nil
  projects.cache = {}
end

return M
