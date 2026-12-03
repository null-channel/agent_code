-- The statusline component: "agent · model · state · context · cost" for
-- the current session, numbers in the shared formatting (agentcode.format).
--
-- The text is safe however it is embedded. In `%{...}` a statusline shows
-- the result as it is; in `%{%...%}`, `%!...` and in most statusline plugins
-- the result is read as statusline format again, where a lone `%` starts an
-- item. No single string reads the same both ways if it holds a `%`, so the
-- default text holds none: the context share uses config.statusline.percent
-- (a full-width percent sign) and any `%` from the server is replaced too.
-- `statusline({ format = "escaped" })` gives `%%` for a format string, and
-- `{ format = "plain" }` the text with a real `%` for Lua code.

local M = {}

local FULLWIDTH_PERCENT = "％"

--- The current session's summary, or "" when there is none.
---@param opts {format: "safe"|"escaped"|"plain"|nil}|nil
---@return string
function M.statusline(opts)
  local ok, text = pcall(M.text)
  if not ok or type(text) ~= "string" then
    return ""
  end
  -- One line; control characters and direction overrides from the server
  -- (an agent id, a model name) shown as visible symbols.
  text = require("agentcode.text").one_line(text)
  local fmt = opts and opts.format or "safe"
  if fmt == "plain" then
    return text
  elseif fmt == "escaped" then
    return (text:gsub("%%", "%%%%"))
  end
  local percent = require("agentcode.config").get().statusline.percent or FULLWIDTH_PERCENT
  if percent:find("%", 1, true) then
    percent = FULLWIDTH_PERCENT
  end
  return (text:gsub("%%", percent))
end

--- The summary with real `%` signs.
---@return string
function M.text()
  local session = require("agentcode.sessions").current()
  if not session or not session.state.session then
    return ""
  end
  local client = require("agentcode.client")
  local conn
  if client.is_disconnected() then
    conn = "reconnecting"
  elseif client.state == "stopped" and client.started_before then
    conn = "offline"
  end
  return require("agentcode.ui.render").summary(session.state, conn, { model = true })
end

return M
