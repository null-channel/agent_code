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
    if d.agent.availability == "removed" then
      M.agents[d.agent.id] = nil
    else
      M.agents[d.agent.id] = d.agent
    end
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
    local machines = require("agentcode.machines")
    if not err and machines.enabled() and not machines.starting_feed then
      -- A machine added since the list was asked for is only told on the
      -- feed as it changes: ask for the list now that the feed is on.
      machines.refresh()
    end
    for _, fn in ipairs(waiting) do
      fn(err)
    end
  end)
end

--- `cb(err, items)` with every page of `session/list` for `params` (at
--- most `max_pages`): with machines, this server's sessions come first and
--- each machine's after them, so one page may not reach them.
---@param params table
---@param cb fun(err: table|nil, items: table[]|nil)
---@param max_pages integer|nil
function M.list_pages(params, cb, max_pages)
  local items, pages = {}, 0
  local function page(cursor)
    local p = vim.deepcopy(params)
    p.cursor = cursor
    client.call("session/list", p, function(err, result)
      if err then
        return cb(err, nil)
      end
      pages = pages + 1
      vim.list_extend(items, (result and result.items) or {})
      local next_cursor = result and result.next_cursor
      if next_cursor and pages < (max_pages or 10) then
        return page(next_cursor)
      end
      cb(nil, items)
    end)
  end
  page(nil)
end

--- Lists every session again (after a machine connected, was lost or was
--- removed) and keeps only those listed.
---@param cb fun(err: table|nil)|nil
function M.relist(cb)
  M.list_pages({ limit = 200, include_archived = true }, function(err, items)
    if not err then
      local fresh = {}
      for _, s in ipairs(items or {}) do
        if type(s) == "table" and s.id then
          fresh[s.id] = s
        end
      end
      M.sessions = fresh
      for _, fn in ipairs(M.listeners) do
        pcall(fn, { type = "sessions.relisted" })
      end
    end
    if cb then
      cb(err)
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
