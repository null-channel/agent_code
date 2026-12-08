-- The connection to the server through the bridge: starts the bridge on first
-- use, sends `initialize`, queues calls until the handshake is done, routes
-- `event` notifications to subscribed sessions and resubscribes them after
-- the bridge reconnects (`bridge/status`) or after the bridge itself was
-- restarted. If the bridge dies it is reported once and started again on the
-- next call.

local config = require("agentcode.config")
local json = require("agentcode.json")
local rpc = require("agentcode.rpc")

local M = {}

M.VERSION = "0.1.0"
M.CLIENT_NAME = "agentcode.nvim"

---@alias agentcode.ConnState "stopped"|"starting"|"ready"

M.state = "stopped" ---@type agentcode.ConnState
M.bridge_state = nil ---@type string|nil last bridge/status state
M.server_info = nil ---@type table|nil the initialize result
M.rpc = nil ---@type agentcode.Rpc|nil
M.queue = {} ---@type {method: string, params: table|nil, cb: function, opts: table|nil}[]
M.dropped = false
M.started_before = false
-- Counts connections: each bridge start and each reconnect of the bridge.
M.conn_id = 0

-- Subscribed sessions by id; each has :on_event(ev) and :resubscribe().
M.sessions = {} ---@type table<string, table>

-- Listeners: "event" (server-scope events), "status" (connection changes),
-- "ready" (the handshake finished, or the bridge reconnected: anything
-- subscribed on the server side must subscribe again).
M.listeners = { event = {}, status = {}, ready = {} }

-- The error the bridge answers with for a request it could not deliver
-- (sent while disconnected, or in flight when the connection dropped).
M.NOT_CONNECTED = -32000

-- The server's error for a call about a machine it relays that is not
-- connected (`data.machine_id` names it).
M.UNAVAILABLE = -32008

-- Callbacks waiting for the connection to be usable again, for a retry.
M.waiters = {} ---@type fun(ok: boolean)[]

local function emit(name, ...)
  for _, fn in ipairs(M.listeners[name]) do
    local ok, err = pcall(fn, ...)
    if not ok then
      require("agentcode.text").notify(tostring(err), vim.log.levels.ERROR)
    end
  end
end

--- Adds a listener for "event" (server-scope events) or "status".
---@param name "event"|"status"|"ready"
---@param fn function
function M.on(name, fn)
  table.insert(M.listeners[name], fn)
end

---@param session table
function M.register(session)
  M.sessions[session.id] = session
end

---@param id string
function M.unregister(id)
  M.sessions[id] = nil
end

local function notify(msg, level)
  require("agentcode.text").notify(msg, level)
end

local function fail_queue(err)
  local queue = M.queue
  M.queue = {}
  for _, q in ipairs(queue) do
    q.cb(err, nil)
  end
end

local function resubscribe_all()
  for _, session in pairs(M.sessions) do
    session:resubscribe()
  end
end

--- Runs the callbacks waiting for the connection.
---@param ok boolean
local function wake(ok)
  local waiters = M.waiters
  M.waiters = {}
  for _, fn in ipairs(waiters) do
    local okc, err = pcall(fn, ok)
    if not okc then
      require("agentcode.text").notify(tostring(err), vim.log.levels.ERROR)
    end
  end
end

local function on_bridge_status(params)
  local state = params and params.state
  M.bridge_state = state
  if state == "connected" then
    if M.dropped and M.state == "ready" then
      M.dropped = false
      M.conn_id = M.conn_id + 1
      resubscribe_all()
      emit("ready")
      wake(true)
    end
  elseif state ~= nil and M.state == "ready" then
    -- disconnected, connecting, or a state this version does not know.
    M.dropped = true
  end
  emit("status")
end

local function on_notification(method, params)
  if method == "event" then
    local sid = type(params) == "table" and params.session_id or nil
    local session = sid and M.sessions[sid]
    if session then
      session:on_event(params)
    elseif type(params) == "table" and params.scope ~= "session" then
      emit("event", params)
    end
  elseif method == "bridge/status" then
    on_bridge_status(params)
  end
end

local function on_exit(code, signal, stderr)
  M.rpc = nil
  local was = M.state
  M.state = "stopped"
  M.bridge_state = nil
  M.dropped = false
  local msg = string.format(
    "the bridge stopped (exit code %s%s)",
    tostring(code),
    signal ~= 0 and (", signal " .. signal) or ""
  )
  if #stderr > 0 then
    msg = msg .. ":\n" .. table.concat(stderr, "\n", math.max(1, #stderr - 4))
  end
  msg = msg .. "\nIt starts again on the next command."
  notify(msg, vim.log.levels.WARN)
  fail_queue({ code = rpc.ERR_CLOSED, message = "the bridge stopped" })
  -- A retry restarts the bridge; it waits for nothing.
  wake(true)
  if was ~= "stopped" then
    emit("status")
  end
end

local function flush_queue()
  local queue = M.queue
  M.queue = {}
  for _, q in ipairs(queue) do
    if M.rpc then
      M.rpc:request(q.method, q.params, q.cb, q.opts)
    else
      q.cb({ code = rpc.ERR_CLOSED, message = "the bridge is not running" }, nil)
    end
  end
end

--- The params of `initialize`.
---@return table
function M.initialize_params()
  return {
    protocol = 1,
    client = { name = M.CLIENT_NAME, version = M.VERSION, kind = "editor" },
    capabilities = json.object(),
  }
end

--- Starts the bridge and the handshake if they are not running. Returns an
--- error when the bridge cannot be started.
---@return agentcode.RpcError|nil
function M.ensure()
  if M.state ~= "stopped" then
    return
  end
  local cfg = config.get()
  local client = rpc.new({
    cmd = config.bridge_cmd(),
    on_notification = on_notification,
    on_exit = on_exit,
    timeout_ms = cfg.request_timeout_ms,
  })
  local ok, err = client:start()
  if not ok then
    notify(
      "could not start the bridge `"
        .. table.concat(config.bridge_cmd(), " ")
        .. "`: "
        .. tostring(err),
      vim.log.levels.ERROR
    )
    local e = { code = rpc.ERR_SPAWN, message = "could not start the bridge: " .. tostring(err) }
    fail_queue(e)
    return e
  end
  M.rpc = client
  M.conn_id = M.conn_id + 1
  M.state = "starting"
  M.bridge_state = nil
  M.dropped = false
  local restarted = M.started_before
  M.started_before = true
  emit("status")
  client:request("initialize", M.initialize_params(), function(ierr, result)
    if M.rpc ~= client then
      return
    end
    if ierr then
      notify("initialize failed: " .. tostring(ierr.message), vim.log.levels.ERROR)
      M.stop()
      fail_queue(ierr)
      return
    end
    M.server_info = result
    M.state = "ready"
    emit("status")
    -- Catch up first, so a queued prompt goes to a session that is current.
    if restarted then
      resubscribe_all()
    end
    flush_queue()
    emit("ready")
    wake(true)
  end)
end

--- Calls `fn(ok)` once the connection can take a call again: at once when
--- it can (or when the bridge is stopped: the next call starts it), else
--- when the handshake finishes or the bridge reconnects. `ok` is false when
--- that takes longer than the request timeout.
---@param fn fun(ok: boolean)
function M.when_connected(fn)
  if M.state == "stopped" or (M.state == "ready" and not M.dropped) then
    vim.schedule(function()
      fn(true)
    end)
    return
  end
  local done = false
  local function once(ok)
    if not done then
      done = true
      fn(ok)
    end
  end
  table.insert(M.waiters, once)
  vim.defer_fn(function()
    for i, w in ipairs(M.waiters) do
      if w == once then
        table.remove(M.waiters, i)
        break
      end
    end
    once(false)
  end, config.get().request_timeout_ms or 30000)
end

--- True for an error that means the call never reached the server or its
--- answer was lost with the connection; not for a stop asked for here.
---@param err agentcode.RpcError|nil
---@return boolean
function M.is_connection_error(err)
  if not err then
    return false
  end
  if err.code == M.NOT_CONNECTED then
    return true
  end
  return err.code == rpc.ERR_CLOSED and not (type(err.data) == "table" and err.data.stopped)
end

local raw_call

--- Calls a method on the server. `cb(err, result)` runs on the main loop.
---
--- A mutating call (one whose params carry an `idempotency_key`) that a
--- reconnect interrupted is sent once more with the same key when the
--- connection is back; the server returns the first result if the first
--- attempt did reach it.
---@param method string
---@param params table|nil
---@param cb fun(err: agentcode.RpcError|nil, result: any)|nil
---@param opts {timeout_ms: integer|nil}|nil
function M.call(method, params, cb, opts)
  cb = cb
    or function(err)
      if err then
        notify(method .. ": " .. tostring(err.message), vim.log.levels.ERROR)
      end
    end
  do
    -- `unavailable` reads the same everywhere: "<name> is not connected".
    -- The server's own words stay in `server_message`.
    local outer = cb
    cb = function(err, result)
      if type(err) == "table" and err.code == M.UNAVAILABLE then
        err.server_message = err.server_message or err.message
        err.message = require("agentcode.machines").not_connected(err)
      end
      outer(err, result)
    end
  end
  if type(params) == "table" and params.idempotency_key ~= nil then
    local inner = cb
    cb = function(err, result)
      -- Only the bridge's own "not connected": when the bridge process
      -- itself dies, it is reported and starts again on the next command.
      if err and err.code == M.NOT_CONNECTED then
        M.when_connected(function(ok)
          if ok then
            raw_call(method, params, inner, opts)
          else
            inner(err, nil)
          end
        end)
        return
      end
      inner(err, result)
    end
  end
  raw_call(method, params, cb, opts)
end

raw_call = function(method, params, cb, opts)
  local spawn_err = M.ensure()
  if M.state == "ready" and M.rpc then
    M.rpc:request(method, params, cb, opts)
  elseif M.state == "starting" then
    table.insert(M.queue, { method = method, params = params, cb = cb, opts = opts })
  else
    vim.schedule(function()
      cb(spawn_err or { code = rpc.ERR_CLOSED, message = "the bridge is not running" }, nil)
    end)
  end
end

--- Stops the bridge. Sessions stay registered and resubscribe when the bridge
--- starts again.
function M.stop()
  local client = M.rpc
  M.rpc = nil
  M.state = "stopped"
  M.bridge_state = nil
  M.dropped = false
  if client then
    client:stop()
  end
  fail_queue({
    code = rpc.ERR_CLOSED,
    message = "the bridge was stopped",
    data = { stopped = true },
  })
  wake(false)
  emit("status")
end

--- Restarts the bridge, for example with another server.
function M.restart()
  M.stop()
  M.started_before = true
  M.ensure()
end

--- True when the bridge reports a dropped connection.
---@return boolean
function M.is_disconnected()
  return M.state == "ready" and M.dropped
end

--- For tests: forget everything without notifying.
function M._reset()
  local old = M.rpc
  M.rpc = nil
  if old then
    old:stop()
  end
  M.state = "stopped"
  M.bridge_state = nil
  M.server_info = nil
  M.queue = {}
  M.dropped = false
  M.started_before = false
  M.sessions = {}
  M.waiters = {}
end

return M
