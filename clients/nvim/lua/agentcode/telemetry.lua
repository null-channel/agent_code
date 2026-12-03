-- `:AgentCode telemetry`: what the server's opt-in telemetry is doing, shown
-- in full (docs/metrics.md section 2): its status and why, exactly what the
-- next report would contain, and the reports sent so far. `on` and `off`
-- ask before changing anything. The plugin itself sends nothing.

local client = require("agentcode.client")
local json = require("agentcode.json")

local api = vim.api

local M = {}

M.buf = nil ---@type integer|nil

local function notify(msg, level)
  require("agentcode.text").notify(msg, level)
end

local function show(lines)
  if not (M.buf and api.nvim_buf_is_valid(M.buf)) then
    local buf = api.nvim_create_buf(false, true)
    pcall(api.nvim_buf_set_name, buf, "agentcode://telemetry")
    vim.bo[buf].buftype = "nofile"
    vim.bo[buf].bufhidden = "hide"
    vim.bo[buf].swapfile = false
    -- Reasons and reports come from the server: no modeline may take effect.
    vim.bo[buf].modeline = false
    vim.bo[buf].filetype = "markdown"
    vim.keymap.set("n", "q", "<cmd>close<cr>", { buffer = buf, silent = true })
    M.buf = buf
  end
  local clean = {}
  for _, line in ipairs(lines) do
    local split = require("agentcode.text").lines(tostring(line))
    vim.list_extend(clean, #split > 0 and split or { "" })
  end
  vim.bo[M.buf].modifiable = true
  api.nvim_buf_set_lines(M.buf, 0, -1, false, clean)
  vim.bo[M.buf].modifiable = false
  if vim.fn.bufwinid(M.buf) == -1 then
    vim.cmd("botright split")
    api.nvim_win_set_buf(0, M.buf)
  end
end

local function status_lines(st)
  local lines = {
    "## Status",
    "",
    "Telemetry is " .. (st.enabled and "**on**" or "**off**") .. ": " .. tostring(st.reason),
  }
  if st.endpoint then
    lines[#lines + 1] = "Reports go to " .. st.endpoint
  end
  lines[#lines + 1] = "Last report: " .. tostring(st.last_report_at or "never")
  return lines
end

--- Loads status, preview and log and shows them; `cb(err)` when drawn.
---@param what string|nil "status", "preview", "log" or nil for all three
---@param cb fun(err: table|nil)|nil
function M.show(what, cb)
  cb = cb or function() end
  local calls = {}
  if not what or what == "status" then
    calls[#calls + 1] = "telemetry/status"
  end
  if not what or what == "preview" then
    calls[#calls + 1] = "telemetry/preview"
  end
  if not what or what == "log" then
    calls[#calls + 1] = "telemetry/log"
  end
  local results, pending, first_err = {}, #calls, nil
  for _, method in ipairs(calls) do
    local params = method == "telemetry/log" and { limit = 20 } or nil
    client.call(method, params, function(err, result)
      results[method] = err and { error = err } or result
      first_err = first_err or err
      pending = pending - 1
      if pending > 0 then
        return
      end
      local lines = { "# agentcode telemetry", "" }
      local st = results["telemetry/status"]
      if st then
        if st.error then
          lines[#lines + 1] = "Status could not be read: " .. tostring(st.error.message)
        else
          vim.list_extend(lines, status_lines(st))
        end
        lines[#lines + 1] = ""
        lines[#lines + 1] = ":AgentCode telemetry on / off changes it (asks first)."
        lines[#lines + 1] = ""
      end
      local pv = results["telemetry/preview"]
      if pv then
        lines[#lines + 1] = "## What the next report would contain"
        lines[#lines + 1] = ""
        if pv.error then
          lines[#lines + 1] = "Could not build the preview: " .. tostring(pv.error.message)
        else
          lines[#lines + 1] = "```json"
          vim.list_extend(lines, json.pretty(pv.report))
          lines[#lines + 1] = "```"
        end
        lines[#lines + 1] = ""
      end
      local log = results["telemetry/log"]
      if log then
        lines[#lines + 1] = "## Reports sent"
        lines[#lines + 1] = ""
        if log.error then
          lines[#lines + 1] = "Could not read the log: " .. tostring(log.error.message)
        elseif #(log.items or {}) == 0 then
          lines[#lines + 1] = "None."
        else
          for _, entry in ipairs(log.items) do
            lines[#lines + 1] = "### " .. tostring(entry.sent_at)
            lines[#lines + 1] = "```json"
            vim.list_extend(lines, json.pretty(entry.report))
            lines[#lines + 1] = "```"
          end
        end
      end
      show(lines)
      cb(first_err)
    end)
  end
end

--- Turns telemetry on or off after asking.
---@param enabled boolean
---@param cb fun(err: table|nil)|nil
function M.set(enabled, cb)
  cb = cb or function() end
  local prompt = enabled
      and "agentcode: turn telemetry on? The server sends the report :AgentCode telemetry preview shows, about once a day."
    or "agentcode: turn telemetry off?"
  require("agentcode.pickers").confirm(prompt, function(yes)
    if not yes then
      notify("telemetry unchanged")
      return cb({ message = "cancelled" })
    end
    client.call("telemetry/set", {
      enabled = enabled,
      idempotency_key = require("agentcode.session").idempotency_key(),
    }, function(err, result)
      if err then
        notify("could not change telemetry: " .. tostring(err.message), vim.log.levels.ERROR)
        return cb(err)
      end
      local st = type(result) == "table" and (result.status or result) or {}
      notify(
        "telemetry is "
          .. ((st.enabled == nil and enabled or st.enabled) and "on" or "off")
          .. (st.reason and (": " .. tostring(st.reason)) or "")
      )
      cb(nil)
    end)
  end)
end

--- `:AgentCode telemetry [status|preview|log|on|off]`.
---@param arg string|nil
function M.command(arg)
  if arg == "on" or arg == "enable" then
    M.set(true)
  elseif arg == "off" or arg == "disable" then
    M.set(false)
  elseif arg == nil or arg == "" or arg == "status" or arg == "preview" or arg == "log" then
    M.show(arg ~= "" and arg or nil)
  else
    notify("telemetry: status, preview, log, on or off", vim.log.levels.WARN)
  end
end

return M
