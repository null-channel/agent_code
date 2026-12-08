-- Line-delimited JSON-RPC 2.0 over a child process's stdin and stdout.
--
-- Spawns the bridge (`agentcode connect --stdio` by default) with vim.system,
-- frames messages one per line, correlates responses with requests, times
-- out calls and delivers notifications. Process callbacks arrive on libuv's
-- loop; everything a caller sees is scheduled onto the main loop, so nothing
-- here blocks the editor and every callback may touch buffers.
--
-- The child runs in its own process group, and stopping it stops the whole
-- group (a bridge may run ssh or a shell of its own).

local json = require("agentcode.json")

local M = {}

-- Error codes for failures on this side of the wire. They never appear in a
-- server response.
M.ERR_TIMEOUT = -32900
M.ERR_CLOSED = -32901
M.ERR_SPAWN = -32902

local uv = vim.uv or vim.loop

---@class agentcode.RpcError
---@field code integer
---@field message string
---@field data any

---@class agentcode.RpcOpts
---@field cmd string[] the command and its arguments
---@field on_notification fun(method: string, params: any)
---@field on_exit fun(code: integer, signal: integer, stderr: string[])|nil
---@field timeout_ms integer|nil default timeout for requests (30 s)
---@field cwd string|nil

---@class agentcode.Rpc
---@field opts agentcode.RpcOpts
---@field proc vim.SystemObj|nil
---@field pending table<integer, {cb: fun(err: agentcode.RpcError|nil, result: any), timer: uv.uv_timer_t|nil, method: string}>
---@field next_id integer
---@field generation integer
local Rpc = {}
Rpc.__index = Rpc

---@param opts agentcode.RpcOpts
---@return agentcode.Rpc
function M.new(opts)
  return setmetatable({
    opts = opts,
    proc = nil,
    pending = {},
    next_id = 0,
    generation = 0,
    stderr = {},
    partial = "",
    inbox = {},
    draining = false,
  }, Rpc)
end

---@return boolean
function Rpc:is_running()
  return self.proc ~= nil
end

local function close_timer(timer)
  if timer and not timer:is_closing() then
    timer:stop()
    timer:close()
  end
end

--- Fails every request still waiting for a response.
---@param err agentcode.RpcError
function Rpc:fail_pending(err)
  local pending = self.pending
  self.pending = {}
  for _, p in pairs(pending) do
    close_timer(p.timer)
    p.cb(err, nil)
  end
end

--- Handles one decoded message from the child. Main loop only.
function Rpc:dispatch(msg)
  if type(msg) ~= "table" then
    return
  end
  if msg.method == nil then
    local id = msg.id
    local p = id ~= nil and self.pending[id] or nil
    if not p then
      return
    end
    self.pending[id] = nil
    close_timer(p.timer)
    if msg.error ~= nil then
      local e = msg.error
      p.cb({ code = e.code or -32603, message = e.message or "error", data = e.data }, nil)
    else
      p.cb(nil, msg.result)
    end
    return
  end
  if msg.id ~= nil then
    -- A request from the other side. Version 1 servers send none; answer so
    -- the sender is not left waiting.
    self:write({
      jsonrpc = "2.0",
      id = msg.id,
      error = { code = -32601, message = "method not found: " .. tostring(msg.method) },
    })
    return
  end
  self.opts.on_notification(msg.method, msg.params)
end

--- Decodes and dispatches the lines received so far. Main loop only.
function Rpc:drain(generation)
  self.draining = false
  if generation ~= self.generation then
    self.inbox = {}
    return
  end
  local lines = self.inbox
  self.inbox = {}
  for _, line in ipairs(lines) do
    if line ~= "" then
      local msg, err = json.decode(line)
      if err then
        self.stderr[#self.stderr + 1] = "bad JSON from the bridge: " .. line:sub(1, 200)
      else
        local ok, cb_err = pcall(self.dispatch, self, msg)
        if not ok then
          require("agentcode.text").notify(tostring(cb_err), vim.log.levels.ERROR)
        end
      end
    end
  end
end

--- Starts the child process. Returns false and a message when it cannot.
---@return boolean ok, string|nil err
function Rpc:start()
  if self.proc then
    return true, nil
  end
  self.generation = self.generation + 1
  local generation = self.generation
  self.stderr = {}
  self.partial = ""
  self.inbox = {}

  local function on_stdout(_, data)
    if generation ~= self.generation then
      return
    end
    if not data then
      return
    end
    local text = self.partial .. data
    local start = 1
    while true do
      local nl = text:find("\n", start, true)
      if not nl then
        break
      end
      local line = text:sub(start, nl - 1)
      if line:sub(-1) == "\r" then
        line = line:sub(1, -2)
      end
      self.inbox[#self.inbox + 1] = line
      start = nl + 1
    end
    self.partial = text:sub(start)
    if not self.draining and #self.inbox > 0 then
      self.draining = true
      vim.schedule(function()
        self:drain(generation)
      end)
    end
  end

  local function on_stderr(_, data)
    if generation ~= self.generation or not data then
      return
    end
    for line in data:gmatch("[^\n]+") do
      self.stderr[#self.stderr + 1] = line
      if #self.stderr > 20 then
        table.remove(self.stderr, 1)
      end
    end
  end

  local function on_exit(obj)
    vim.schedule(function()
      if generation ~= self.generation then
        return
      end
      -- Deliver whatever arrived before the exit first.
      self:drain(generation)
      self.proc = nil
      self.generation = self.generation + 1
      self:fail_pending({ code = M.ERR_CLOSED, message = "the bridge exited" })
      if self.opts.on_exit then
        self.opts.on_exit(obj.code, obj.signal, self.stderr)
      end
    end)
  end

  local ok, proc = pcall(vim.system, self.opts.cmd, {
    stdin = true,
    stdout = on_stdout,
    stderr = on_stderr,
    text = true,
    detach = true,
    cwd = self.opts.cwd,
  }, on_exit)
  if not ok then
    self.generation = self.generation + 1
    return false, tostring(proc)
  end
  self.proc = proc
  return true, nil
end

--- Writes one message. Returns false when the process is gone.
---@return boolean
function Rpc:write(msg)
  if not self.proc then
    return false
  end
  local ok = pcall(self.proc.write, self.proc, json.encode(msg) .. "\n")
  return ok
end

--- Sends a request. `cb(err, result)` runs on the main loop exactly once:
--- with the result, the server's error, or a local error (timeout, closed).
---@param method string
---@param params table|nil
---@param cb fun(err: agentcode.RpcError|nil, result: any)
---@param opts {timeout_ms: integer|nil}|nil
---@return integer|nil id
function Rpc:request(method, params, cb, opts)
  if not self.proc then
    vim.schedule(function()
      cb({ code = M.ERR_CLOSED, message = "the bridge is not running" }, nil)
    end)
    return nil
  end
  self.next_id = self.next_id + 1
  local id = self.next_id
  local timeout = (opts and opts.timeout_ms) or self.opts.timeout_ms or 30000
  -- `timeout_ms = 0`: no time limit (a clone can take minutes).
  local timer = timeout > 0 and uv.new_timer() or nil
  local entry = { cb = cb, timer = timer, method = method }
  self.pending[id] = entry
  if timer then
    timer:start(timeout, 0, function()
      vim.schedule(function()
        if self.pending[id] == entry then
          self.pending[id] = nil
          close_timer(timer)
          cb({ code = M.ERR_TIMEOUT, message = method .. " timed out" }, nil)
        end
      end)
    end)
  end
  local msg = { jsonrpc = "2.0", id = id, method = method, params = params or json.object() }
  if not self:write(msg) then
    self.pending[id] = nil
    close_timer(timer)
    vim.schedule(function()
      cb({ code = M.ERR_CLOSED, message = "could not write to the bridge" }, nil)
    end)
  end
  return id
end

--- Sends a notification.
---@param method string
---@param params table|nil
function Rpc:notify(method, params)
  self:write({ jsonrpc = "2.0", method = method, params = params or json.object() })
end

--- Stops the child and its process group. Pending requests fail; on_exit is
--- not called for a stop asked for here.
function Rpc:stop()
  local proc = self.proc
  self.proc = nil
  self.generation = self.generation + 1
  self:fail_pending({
    code = M.ERR_CLOSED,
    message = "the bridge was stopped",
    data = { stopped = true },
  })
  if not proc then
    return
  end
  pcall(proc.write, proc, nil)
  local pid = proc.pid
  if pid then
    M.kill_group(pid, "sigterm")
    local timer = uv.new_timer()
    if timer then
      timer:start(1000, 0, function()
        close_timer(timer)
        if not proc:is_closing() then
          M.kill_group(pid, "sigkill")
        end
      end)
    end
  end
end

--- Signals a process group led by `pid` (a child started detached), or the
--- process alone when there is no such group.
---@param pid integer
---@param signal string
function M.kill_group(pid, signal)
  local ok, res = pcall(uv.kill, -pid, signal)
  if not ok or not res then
    pcall(uv.kill, pid, signal)
  end
end

return M
