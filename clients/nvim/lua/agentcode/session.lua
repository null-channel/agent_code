-- One session as the plugin holds it: the reducer, the subscription and the
-- calls that act on the session (send, interrupt, respond, page back).
--
-- Listeners (`session:on(name, fn)`):
--   "change"          the state changed; the UI redraws on its own timer
--   "request_opened"  fn(request): a live request.opened event
--   "gone"            the server does not know the session (any more)
--   <event type>      fn(payload) for every applied event, for example
--                     "turn.completed" with the turn; the payload is the
--                     event's turn, item or request when it has one,
--                     otherwise its data

local client = require("agentcode.client")
local state_mod = require("agentcode.state")

local M = {}

local NOT_FOUND = -32003

---@class agentcode.Session
---@field id string
---@field state agentcode.State
---@field listeners table<string, function[]>
---@field subscribing boolean
---@field resubscribe_after boolean
---@field answering table<string, boolean> requests answered here, awaiting the server
---@field unavailable string|nil the machine id, while the session's computer is not connected
local Session = {}
Session.__index = Session
M.Session = Session

local function notify(msg, level)
  require("agentcode.text").notify(msg, level)
end

local counter = 0
--- A fresh idempotency key.
---@return string
function M.idempotency_key()
  counter = counter + 1
  local uv = vim.uv or vim.loop
  return string.format(
    "nvim-%x-%x-%d-%d",
    uv.hrtime(),
    uv.os_getpid(),
    counter,
    math.random(1, 1e9)
  )
end

--- A session object, registered with the connection so it gets events.
--- Call :subscribe() to load it.
---@param id string
---@return agentcode.Session
function M.new(id)
  local self = setmetatable({
    id = id,
    state = state_mod.new(id),
    listeners = {},
    subscribing = false,
    resubscribe_after = false,
    sub_gen = 0,
    sub_waiters = {},
    answering = {},
  }, Session)
  client.register(self)
  return self
end

--- Adds a listener; returns a function that removes it.
---@param name string
---@param fn function
---@return fun()
function Session:on(name, fn)
  local list = self.listeners[name] or {}
  self.listeners[name] = list
  list[#list + 1] = fn
  return function()
    for i, f in ipairs(list) do
      if f == fn then
        table.remove(list, i)
        return
      end
    end
  end
end

function Session:emit(name, ...)
  for _, fn in ipairs(self.listeners[name] or {}) do
    local ok, err = pcall(fn, ...)
    if not ok then
      notify(tostring(err), vim.log.levels.ERROR)
    end
  end
end

--- Subscribes (or resubscribes with the last seq seen). `opts.full` asks for
--- a snapshot. `cb(err)` runs once the result is applied.
---
--- While a subscribe is in flight another one is folded into it (it runs
--- once the first is applied, if the state still needs it), unless
--- `opts.restart` is set: then the one in flight is abandoned and a new one
--- goes out at once. A reconnect restarts, because a call in flight across a
--- reconnect may never be answered by the new connection.
---@param opts {full: boolean|nil, restart: boolean|nil}|nil
---@param cb fun(err: table|nil)|nil
function Session:subscribe(opts, cb)
  opts = opts or {}
  if cb then
    table.insert(self.sub_waiters, cb)
  end
  if self.subscribing and not opts.restart then
    self.resubscribe_after = true
    return
  end
  self.sub_gen = self.sub_gen + 1
  local gen = self.sub_gen
  self.subscribing = true
  self.resubscribe_after = false
  local params = { session_id = self.id }
  if not opts.full and self.state.cursor ~= nil then
    params.after_seq = self.state.cursor
  end
  local function finish(err)
    local waiters = self.sub_waiters
    self.sub_waiters = {}
    for _, w in ipairs(waiters) do
      w(err)
    end
  end
  client.call("session/subscribe", params, function(err, result)
    if gen ~= self.sub_gen then
      -- Superseded by a newer subscribe; its result is the one that counts.
      return
    end
    self.subscribing = false
    if err then
      local machines = require("agentcode.machines")
      if machines.is_unavailable(err) then
        -- Its computer is not connected: say so once, and subscribe again
        -- when `machine.changed` says it is back (agentcode.sessions).
        local first = self.unavailable == nil
        self.unavailable = (type(err.data) == "table" and err.data.machine_id)
          or machines.of_session(self)
          or "?"
        if first then
          notify(tostring(err.message), vim.log.levels.WARN)
        end
        -- `machine.changed` comes on the server feed.
        require("agentcode.feed").start()
        self:emit("change")
        finish(err)
        return
      end
      if err.code == NOT_FOUND then
        notify("the server does not know session " .. self.id, vim.log.levels.WARN)
        self:emit("gone")
      elseif client.is_connection_error(err) then
        -- The connection dropped under the call; the reconnect resubscribes.
        if self.resubscribe_after then
          self.resubscribe_after = false
          client.when_connected(function(ok)
            if ok and not self.subscribing then
              self:subscribe()
            end
          end)
        end
      else
        notify(
          "could not subscribe to " .. self.id .. ": " .. tostring(err.message),
          vim.log.levels.WARN
        )
      end
      finish(err)
      return
    end
    -- After a reconnect the requests that opened meanwhile arrive in the
    -- replay or the snapshot, not as live events; announce them the same
    -- way. On the first load nothing is announced: the user is opening the
    -- session and sees its requests.
    self.unavailable = nil
    local was_loaded = self.state.cursor ~= nil
    local open_before = {}
    for _, req in ipairs(self.state:open_requests()) do
      open_before[req.id] = true
    end
    local turns_before = M.turn_marks(self.state)
    local r = self.state:apply_subscribe(result)
    if was_loaded then
      for _, req in ipairs(self.state:open_requests()) do
        if not open_before[req.id] then
          self:emit("request_opened", req)
        end
      end
      -- Turns that started or ended while the connection was down arrive
      -- here too, not as live events: announce them the same way, so the
      -- quickfix list, the reloads and the User events still happen.
      self:emit_caught_up_turns(turns_before)
    end
    self:emit("change")
    self:emit("subscribed")
    if r == "resync" then
      self:subscribe()
    elseif r == "resync_full" or r == "not_synced" then
      self:subscribe({ full = true })
    elseif self.resubscribe_after then
      self.resubscribe_after = false
      if self.state.sync ~= "synced" then
        self:subscribe()
      end
    end
    finish(nil)
  end, { timeout_ms = 120000 })
  -- After the call: it may have started the bridge, a new connection.
  self.sub_conn = client.conn_id
end

--- What is known of the held turns before a resubscribe: status by turn id,
--- and the highest turn index held.
---@param st agentcode.State
---@return {status: table<string, string>, max_index: integer}
function M.turn_marks(st)
  local marks = { status = {}, max_index = -1 }
  for _, t in ipairs(st.turns) do
    marks.status[t.id] = t.status or "running"
    if type(t.index) == "number" and t.index > marks.max_index then
      marks.max_index = t.index
    end
  end
  return marks
end

--- Emits `turn.started` for turns newer than any held before, and
--- `turn.completed` for turns that are over now but were not (or were not
--- held) before. Older turns a snapshot brings in for the first time are
--- history, not news, and are not announced.
---@param before {status: table<string, string>, max_index: integer}
function Session:emit_caught_up_turns(before)
  for _, t in ipairs(self.state.turns) do
    local was = before.status[t.id]
    local new = was == nil and type(t.index) == "number" and t.index > before.max_index
    if new then
      self:emit("turn.started", t)
    end
    if (new or was == "running") and t.status ~= nil and t.status ~= "running" then
      self:emit("turn.completed", t)
    end
  end
end

--- Resubscribes with the last seq seen, after a reconnect or a lost sync,
--- abandoning a subscribe in flight on an earlier connection (one sent on
--- the current connection is answered there).
function Session:resubscribe()
  if self.subscribing and self.sub_conn == client.conn_id then
    self.resubscribe_after = true
    return
  end
  self:subscribe({ restart = true })
end

local function payload(ev)
  local d = ev.data
  if type(d) ~= "table" then
    return d
  end
  return d.turn or d.item or d.request or d
end

--- Applies an event from the session feed.
---@param ev table
function Session:on_event(ev)
  local r = self.state:apply_event(ev)
  if r == "resync" then
    self:emit("change")
    self:subscribe()
    return
  end
  if r == "changed" then
    if ev.type == "request.opened" then
      self:emit("request_opened", ev.data.request)
    elseif ev.type == "request.resolved" and ev.data.request then
      self.answering[ev.data.request.id] = nil
    end
    self:emit(ev.type, payload(ev))
  end
  if r == "changed" or r == "skipped" then
    self:emit("change")
  end
end

---@return table|nil
function Session:info()
  return self.state.session
end

---@return table
function Session:capabilities()
  return self.state:capabilities()
end

--- Sends a prompt: content blocks (or plain text). Starts a turn, or adds
--- to the running turn when the session can be steered.
---@param input table[]|string
---@param cb fun(err: table|nil, result: table|nil)|nil
function Session:send(input, cb)
  cb = cb
    or function(err)
      if err then
        notify("could not send: " .. tostring(err.message), vim.log.levels.ERROR)
      end
    end
  if type(input) == "string" then
    input = { { type = "text", text = input } }
  end
  local method = "turn/start"
  if self.state:running_turn() then
    if self:capabilities().steer then
      method = "turn/steer"
    else
      cb({
        code = -32004,
        message = "a turn is running; stop it first (this agent cannot take input mid-turn)",
      })
      return
    end
  end
  local done = cb
  client.call(method, {
    session_id = self.id,
    input = input,
    idempotency_key = M.idempotency_key(),
  }, function(err, result)
    if not err then
      return done(nil, result)
    end
    -- A turn refused because the session's agent comes from a project no
    -- longer trusted: say so, and what to do, instead of the raw error.
    require("agentcode.trust").explain_turn(err, self, function(message)
      if message then
        err = vim.tbl_extend("force", err, { message = message })
      end
      done(err, nil)
    end)
  end)
end

--- Asks the agent to stop the running turn.
---@param cb fun(err: table|nil, result: table|nil)|nil
function Session:interrupt(cb)
  client.call("turn/interrupt", { session_id = self.id }, cb)
end

--- Answers a request. The reply and the request.resolved event may arrive in
--- either order; both update the request.
---@param request_id string
---@param resolution table
---@param cb fun(err: table|nil, result: table|nil)|nil
function Session:respond(request_id, resolution, cb)
  self.answering[request_id] = true
  self:emit("change")
  client.call("request/respond", {
    session_id = self.id,
    request_id = request_id,
    resolution = resolution,
    idempotency_key = M.idempotency_key(),
  }, function(err, result)
    self.answering[request_id] = nil
    if err then
      notify("could not answer the request: " .. tostring(err.message), vim.log.levels.WARN)
    elseif type(result) == "table" and type(result.request) == "table" then
      local held = self.state:request(request_id)
      if held and held.status == "open" then
        self.state:upsert_request(result.request)
      end
    end
    self:emit("change")
    if cb then
      cb(err, result)
    end
  end)
end

--- Changes a setting (`model`, `effort`, `permission_mode` or a
--- driver-defined key). `cb(err, result)` gets `{config, effect}`, where
--- effect is `immediate`, `next_turn` or `restart_required`.
---@param key string
---@param value any
---@param cb fun(err: table|nil, result: table|nil)|nil
function Session:set_config(key, value, cb)
  client.call("session/set_config", {
    session_id = self.id,
    key = key,
    value = value,
    idempotency_key = M.idempotency_key(),
  }, function(err, result)
    if not err and type(result) == "table" and type(result.config) == "table" then
      local info = self.state.session
      if info then
        info.config = result.config
        self.state.changes.session = true
        self:emit("change")
      end
    end
    if cb then
      cb(err, result)
    end
  end)
end

--- Loads the next page of older items, when there is one.
---@param limit integer|nil
---@param cb fun(err: table|nil)|nil
function Session:load_older(limit, cb)
  local params = self.state:older_page_params(limit)
  if not params then
    if cb then
      cb(nil)
    end
    return
  end
  client.call("session/items", params, function(err, result)
    if not err and type(result) == "table" then
      self.state:apply_page(result)
      self:emit("change")
    elseif err then
      notify("could not load older items: " .. tostring(err.message), vim.log.levels.WARN)
    end
    if cb then
      cb(err)
    end
  end)
end

--- Stops receiving events for the session.
function Session:unsubscribe()
  client.unregister(self.id)
  if client.state == "ready" then
    client.call("session/unsubscribe", { session_id = self.id }, function() end)
  end
end

return M
