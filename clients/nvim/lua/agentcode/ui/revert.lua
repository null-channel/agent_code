-- `:AgentCode revert`: restores files to before a turn after showing what
-- will change and asking (docs/clients.md section 2.5). The files it
-- restored are reviewed as a turn's changes are (agentcode.ui.review).

local client = require("agentcode.client")

local M = {}

local function notify(msg, level)
  require("agentcode.text").notify(msg, level)
end

local function review()
  return require("agentcode.ui.review")
end

--- Turns a revert can go back to, newest first: with a checkpoint before
--- them and not undone.
---@param session agentcode.Session
---@return table[]
function M.revert_points(session)
  local out = {}
  for i = #session.state.turns, 1, -1 do
    local turn = session.state.turns[i]
    if not turn.rewound_at and turn.checkpoint and turn.checkpoint.before then
      out[#out + 1] = turn
    end
  end
  return out
end

--- What reverting to before `turn` would change: `cb(err, files, branch_switch)`.
---@param session agentcode.Session
---@param turn table
---@param cb fun(err: table|nil, files: table[]|nil, branch_switch: table|nil)
function M.revert_preview(session, turn, cb)
  client.call(
    "workspace/diff",
    { session_id = session.id, from = turn.id, to = "now", comparison = "workspace" },
    function(err, result)
      cb(err, not err and ((result and result.files) or {}) or nil, result and result.branch_switch)
    end
  )
end

--- Reverts to before `turn` after showing which files change and asking.
--- Without a turn it asks for one. `cb(err, result)` gets the
--- `workspace/revert` result.
---@param session agentcode.Session
---@param turn table|nil
---@param cb fun(err: table|nil, result: table|nil)|nil
function M.revert(session, turn, cb)
  cb = cb or function() end
  local pickers = require("agentcode.pickers")
  if session.state:running_turn() then
    notify("a turn is running; stop it before reverting", vim.log.levels.WARN)
    return cb({ message = "running" })
  end
  if not turn then
    local points = M.revert_points(session)
    if #points == 0 then
      notify("nothing to revert: no turn has a checkpoint (is the project a git repository?)")
      return cb({ message = "no checkpoint" })
    end
    pickers.select(points, {
      prompt = "agentcode: revert to before",
      format_item = function(t)
        return review().describe_turn(session, t)
      end,
    }, function(choice)
      if choice then
        M.revert(session, choice, cb)
      end
    end)
    return
  end
  M.revert_preview(session, turn, function(err, files, switch)
    if err then
      notify("could not compute the revert: " .. tostring(err.message), vim.log.levels.ERROR)
      return cb(err)
    end
    local label = "Turn " .. tostring((turn.index or 0) + 1)
    local names = {}
    for _, f in ipairs(files) do
      names[#names + 1] =
        string.format("%s (undoing +%d -%d)", f.path, f.added or 0, f.removed or 0)
    end
    local what = #files == 0 and "no file will change"
      or (
        #files
        .. " file"
        .. (#files == 1 and "" or "s")
        .. " will change: "
        .. table.concat(names, ", ")
      )
    if switch then
      what = string.format(
        "Warning: branch switch from %s to %s. Restoring the full checkpoint keeps the current checkout. %s",
        switch.from,
        switch.to,
        what
      )
    end
    local rewind = session:capabilities().rewind
    local choices = {}
    if rewind and rewind ~= "none" then
      choices[#choices + 1] =
        { files_only = false, label = "Revert files and undo the conversation" }
    end
    choices[#choices + 1] =
      { files_only = true, label = "Revert files only (the agent keeps the conversation)" }
    choices[#choices + 1] = { cancel = true, label = "Cancel" }
    pickers.select(choices, {
      prompt = string.format("agentcode: revert to before %s? %s", label, what),
      format_item = function(c)
        return c.label
      end,
    }, function(choice)
      if not choice or choice.cancel then
        return cb({ message = "cancelled" })
      end
      client.call("workspace/revert", {
        session_id = session.id,
        to_turn = turn.id,
        files_only = choice.files_only or nil,
        idempotency_key = require("agentcode.session").idempotency_key(),
      }, function(rerr, result)
        if rerr then
          notify("revert failed: " .. tostring(rerr.message), vim.log.levels.ERROR)
          return cb(rerr)
        end
        result = result or {}
        local restored = result.files or {}
        local msg = string.format(
          "restored %d file%s to before %s; %s",
          #restored,
          #restored == 1 and "" or "s",
          label,
          result.conversation_rewound
              and ("the conversation was rewound too (" .. #(result.rewound_turn_ids or {}) .. " turn" .. (#(result.rewound_turn_ids or {}) == 1 and "" or "s") .. " undone)")
            or "the conversation was not rewound"
        )
        notify(msg)
        local by_path = {}
        for _, f in ipairs(files) do
          by_path[f.path] = f
        end
        local changed = {}
        for _, p in ipairs(restored) do
          changed[#changed + 1] = by_path[p]
            or { path = p, added = 0, removed = 0, change = "modified", unified = "" }
        end
        review().apply_changes(session, turn, changed, {
          title = "reverted to before " .. label,
          why = "a revert changed this file on disk",
          quickfix = false,
        })
        cb(nil, result)
      end)
    end)
  end)
end

return M
