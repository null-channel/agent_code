-- A session handle for scripts: what `require("agentcode").sessions.create`
-- returns at once, before the server has answered. Calls made on it wait
-- for the session and then go to it:
--
--   local s = require("agentcode").sessions.create({ agent = "reviewer" })
--   s:send("review the staged diff")
--   s:on("turn.completed", function(turn) ... end)
--
-- Once the session exists, `s.id`, `s.state` and every other field of the
-- session object read through to it, and `s.session` is the object itself.
-- If creating it failed, queued calls are dropped and `s.error` says why.

local M = {}

---@class agentcode.Handle
---@field session agentcode.Session|nil
---@field error table|nil
---@field queue fun(s: agentcode.Session)[]
local Handle = {}

Handle.__index = function(self, key)
  local method = Handle[key]
  if method ~= nil then
    return method
  end
  local s = rawget(self, "session")
  if s then
    local v = s[key]
    if type(v) == "function" then
      return function(_, ...)
        return v(s, ...)
      end
    end
    return v
  end
  return nil
end

--- A handle waiting for its session.
---@return agentcode.Handle
function M.new()
  return setmetatable({ queue = {} }, Handle)
end

--- Runs `fn(session)` now if the session exists, else once it does.
---@param fn fun(s: agentcode.Session)
function Handle:with(fn)
  local s = rawget(self, "session")
  if s then
    fn(s)
  elseif not rawget(self, "error") then
    table.insert(self.queue, fn)
  end
end

--- Called with the result of creating the session.
---@param err table|nil
---@param session agentcode.Session|nil
function Handle:resolve(err, session)
  local queue = self.queue
  self.queue = {}
  if err or not session then
    rawset(self, "error", err or { message = "no session" })
    return
  end
  rawset(self, "session", session)
  for _, fn in ipairs(queue) do
    local ok, e = pcall(fn, session)
    if not ok then
      require("agentcode.text").notify(tostring(e), vim.log.levels.ERROR)
    end
  end
end

--- True once the session exists.
---@return boolean
function Handle:ready()
  return rawget(self, "session") ~= nil
end

--- Waits (running the event loop) until the session exists or `timeout_ms`
--- passes. Returns the session or nil.
---@param timeout_ms integer|nil
---@return agentcode.Session|nil
function Handle:wait(timeout_ms)
  vim.wait(timeout_ms or 10000, function()
    return rawget(self, "session") ~= nil or rawget(self, "error") ~= nil
  end, 10)
  return rawget(self, "session")
end

--- Adds a listener (see agentcode.session). Returns a function that removes
--- it, which works before the session exists too.
---@param name string
---@param fn function
---@return fun()
function Handle:on(name, fn)
  local off, removed = nil, false
  self:with(function(s)
    if not removed then
      off = s:on(name, fn)
    end
  end)
  return function()
    removed = true
    if off then
      off()
    end
  end
end

for _, name in ipairs({ "send", "interrupt", "respond", "set_config", "load_older" }) do
  Handle[name] = function(self, ...)
    local args = { n = select("#", ...), ... }
    self:with(function(s)
      s[name](s, unpack(args, 1, args.n))
    end)
  end
end

return M
