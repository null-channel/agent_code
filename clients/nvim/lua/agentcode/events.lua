-- `User` autocommands for scripts and configuration:
--
--   AgentCodeTurnStarted    data = { session_id, turn }
--   AgentCodeTurnCompleted  data = { session_id, turn }
--   AgentCodeRequestOpened  data = { session_id, request }
--   AgentCodeFilesChanged   data = { session_id, turn_id, files, paths }
--
-- They fire for every session this editor holds, for live events (not for
-- history loaded when a session opens). A request that opened, or a turn
-- that started or ended, while the connection was down fires once the
-- session catches up (in a replay or a snapshot).

local M = {}

--- Fires `User AgentCode<name>` with `data`.
---@param name string
---@param data table
function M.fire(name, data)
  local ok, err = pcall(vim.api.nvim_exec_autocmds, "User", {
    pattern = "AgentCode" .. name,
    modeline = false,
    data = data,
  })
  if not ok then
    -- Through the plugin's notify: the error is the user's own (often a
    -- traceback over several lines), shown on one line without the
    -- press-enter prompt, all of it in :messages.
    require("agentcode.text").notify(
      "a User AgentCode" .. name .. " autocommand failed: " .. tostring(err),
      vim.log.levels.ERROR
    )
  end
end

--- Connects a session's events to the autocommands.
---@param session agentcode.Session
function M.attach(session)
  session:on("turn.started", function(turn)
    M.fire("TurnStarted", { session_id = session.id, turn = turn })
  end)
  session:on("turn.completed", function(turn)
    M.fire("TurnCompleted", { session_id = session.id, turn = turn })
  end)
  session:on("request_opened", function(request)
    M.fire("RequestOpened", { session_id = session.id, request = request })
  end)
end

return M
