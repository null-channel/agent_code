-- The statusline component: "agent · state · context · cost" for the current
-- session, numbers in the shared formatting (agentcode.format).

local M = {}

--- The current session's summary, or "" when there is none.
---@return string
function M.statusline()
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
  return require("agentcode.ui.render").summary(session.state, conn)
end

return M
