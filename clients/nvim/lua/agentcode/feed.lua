-- The server-wide feed (`server/subscribe`): session summaries kept current
-- by `session.created`, `session.changed` and `session.deleted`, so the
-- session picker shows live status, and agents by `agent.changed`.
--
-- The feed starts on first use (the session picker, :checkhealth) and is
-- subscribed again whenever the connection is ready after a reconnect.

local client = require("agentcode.client")

local M = {}

M.active = false
M.sessions = {} ---@type table<string, table> SessionSummary by id
M.agents = {} ---@type table<string, table> AgentInfo by id
M.listeners = {} ---@type fun(ev: table)[]

local function key(ts)
  return require("agentcode.state").ts_key(ts)
end

--- Keeps the newer of a held summary and `summary`.
---@param summary table
function M.put(summary)
  if type(summary) ~= "table" or not summary.id then
    return
  end
  local held = M.sessions[summary.id]
  if held and key(held.updated_at) > key(summary.updated_at) then
    return
  end
  M.sessions[summary.id] = summary
end

--- Applies a server-scope event.
---@param ev table
function M.apply(ev)
  local d = type(ev.data) == "table" and ev.data or {}
  if ev.type == "session.created" or ev.type == "session.changed" then
    M.put(d.session)
  elseif ev.type == "session.deleted" and type(d.session) == "table" then
    M.sessions[d.session.id] = nil
  elseif ev.type == "agent.changed" and type(d.agent) == "table" and d.agent.id then
    M.agents[d.agent.id] = d.agent
  else
    return
  end
  for _, fn in ipairs(M.listeners) do
    pcall(fn, ev)
  end
end

--- Subscribes to the feed if not yet subscribed; `cb(err)` when done.
---@param cb fun(err: table|nil)|nil
function M.start(cb)
  cb = cb or function() end
  if M.active then
    cb(nil)
    return
  end
  M.active = true
  M.subscribe(cb)
end

--- Sends `server/subscribe`, unless one is in flight.
---@param cb fun(err: table|nil)|nil
function M.subscribe(cb)
  cb = cb or function() end
  if M.pending then
    table.insert(M.pending, cb)
    return
  end
  M.pending = { cb }
  client.call("server/subscribe", nil, function(err)
    local waiting = M.pending or {}
    M.pending = nil
    if err and not client.is_connection_error(err) then
      M.active = false
    end
    for _, fn in ipairs(waiting) do
      fn(err)
    end
  end)
end

--- Summaries in `session/list` order: newest activity first.
---@param filter fun(s: table): boolean|nil
---@return table[]
function M.list(filter)
  local out = {}
  for _, s in pairs(M.sessions) do
    if not filter or filter(s) then
      out[#out + 1] = s
    end
  end
  table.sort(out, function(a, b)
    local ka, kb = key(a.updated_at), key(b.updated_at)
    if ka ~= kb then
      return ka > kb
    end
    return a.id > b.id
  end)
  return out
end

client.on("event", function(ev)
  if type(ev) == "table" then
    M.apply(ev)
  end
end)

client.on("ready", function()
  if M.active and not M.pending then
    M.subscribe()
  end
end)

--- For tests.
function M._reset()
  M.active = false
  M.pending = nil
  M.sessions = {}
  M.agents = {}
end

return M
