-- A short-lived second bridge, started with `--no-start` so it never starts
-- a server: for questions asked before the user does anything (the reopen
-- offer at startup, :checkhealth). It runs `initialize` and the given calls
-- in order, then stops. When no server is running the bridge answers with
-- an error at once and nothing else happens.

local client = require("agentcode.client")
local config = require("agentcode.config")
local rpc = require("agentcode.rpc")

local M = {}

--- Runs `calls` ({method, params} pairs, or functions of the previous
--- results returning one) one after another. `cb(err, results)` gets the
--- results by index; err is the first failure.
---@param calls (table|fun(results: table[]): table|nil)[]
---@param cb fun(err: table|nil, results: table[])
---@param opts {timeout_ms: integer|nil}|nil
function M.run(calls, cb, opts)
  opts = opts or {}
  local cmd = config.bridge_cmd()
  cmd[#cmd + 1] = "--no-start"
  local done = false
  local r
  local results = {}
  local function finish(err)
    if done then
      return
    end
    done = true
    if r then
      r:stop()
    end
    cb(err, results)
  end
  r = rpc.new({
    cmd = cmd,
    on_notification = function() end,
    on_exit = function(code)
      finish({ code = rpc.ERR_CLOSED, message = "the bridge exited (" .. tostring(code) .. ")" })
    end,
    timeout_ms = opts.timeout_ms or 5000,
  })
  local ok, err = r:start()
  if not ok then
    done = true
    cb({ code = rpc.ERR_SPAWN, message = tostring(err) }, results)
    return
  end
  local i = 0
  local function step()
    i = i + 1
    local c = calls[i]
    if type(c) == "function" then
      c = c(results)
    end
    if not c then
      return finish(nil)
    end
    r:request(c[1], c[2], function(cerr, result)
      if cerr then
        return finish(cerr)
      end
      results[i] = result
      step()
    end)
  end
  r:request("initialize", client.initialize_params(), function(ierr, iresult)
    if ierr then
      return finish(ierr)
    end
    -- The handshake's result, for calls that depend on what it says.
    results.initialize = iresult
    step()
  end)
end

--- Like `run`, but waits for the answer (for :checkhealth, which must
--- report synchronously). Returns err, results.
---@param calls table[]
---@param timeout_ms integer|nil
---@return table|nil err, table[] results
function M.run_sync(calls, timeout_ms)
  local out
  M.run(calls, function(err, results)
    out = { err, results }
  end, { timeout_ms = timeout_ms })
  vim.wait(timeout_ms or 5000, function()
    return out ~= nil
  end, 10)
  if not out then
    return { message = "no answer within " .. tostring(timeout_ms or 5000) .. " ms" }, {}
  end
  return out[1], out[2]
end

return M
