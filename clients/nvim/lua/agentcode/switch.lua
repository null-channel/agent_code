-- Switching model, effort and permission mode (`:AgentCode model`, `effort`,
-- `mode`). The choices are exactly what the session's capabilities list:
-- `capabilities.config` for model, effort and driver-defined options, and
-- `capabilities.permission_modes` for the mode. The change goes through
-- `session/set_config`, and the message says when it takes effect.

local pickers = require("agentcode.pickers")

local M = {}

local function notify(msg, level)
  require("agentcode.text").notify(msg, level)
end

M.EFFECT_TEXT = {
  immediate = "now",
  next_turn = "from the next turn",
  restart_required = "after the agent restarts",
}

M.MODE_TEXT = {
  ask = "ask before edits and commands",
  accept_edits = "edits allowed, commands ask",
  plan = "read-only: the agent proposes, changes nothing",
  auto = "the agent's own sandbox or classifier decides",
  full_access = "no prompts at all",
}

--- When a change takes effect, in words. An unknown effect reads as
--- needing a restart, as the server treats it.
---@param effect string|nil
---@return string
function M.effect_text(effect)
  return M.EFFECT_TEXT[effect] or M.EFFECT_TEXT.restart_required
end

--- The config option with this key in the session's capabilities.
---@param session agentcode.Session
---@param key string
---@return table|nil
function M.option(session, key)
  for _, o in ipairs(session:capabilities().config or {}) do
    if o.key == key then
      return o
    end
  end
  return nil
end

--- The choices for a key: `{value, label, description}` entries.
---@param session agentcode.Session
---@param key string "model", "effort", "permission_mode" or a driver key
---@return table[]
function M.choices(session, key)
  local out = {}
  if key == "permission_mode" then
    for _, mode in ipairs(session:capabilities().permission_modes or {}) do
      out[#out + 1] = { value = mode, label = mode, description = M.MODE_TEXT[mode] }
    end
    return out
  end
  local o = M.option(session, key)
  if not o then
    return out
  end
  if o.kind == "boolean" then
    return {
      { value = true, label = "on" },
      { value = false, label = "off" },
    }
  end
  for _, c in ipairs(o.choices or {}) do
    out[#out + 1] =
      { value = c.value, label = c.label or tostring(c.value), description = c.description }
  end
  return out
end

--- The current value of a key.
---@param session agentcode.Session
---@param key string
---@return any
function M.current(session, key)
  local cfg = (session.state.session or {}).config or {}
  local v
  if key == "model" or key == "effort" or key == "permission_mode" then
    v = cfg[key]
  else
    v = (cfg.options or {})[key]
  end
  if v == nil then
    local o = M.option(session, key)
    v = o and o.default
  end
  return v
end

local NAMES = { model = "model", effort = "effort", permission_mode = "permission mode" }

--- Applies a value. A value not among the choices is refused here.
---@param session agentcode.Session
---@param key string
---@param value any
---@param cb fun(err: table|nil, result: table|nil)|nil
function M.apply(session, key, value, cb)
  cb = cb or function() end
  local name = NAMES[key] or key
  local found
  for _, c in ipairs(M.choices(session, key)) do
    if c.value == value or tostring(c.value) == tostring(value) then
      found = c
    end
  end
  if not found then
    notify(tostring(value) .. " is not a " .. name .. " this session offers", vim.log.levels.WARN)
    return cb({ message = "not offered" })
  end
  local function go()
    session:set_config(key, found.value, function(err, result)
      if err then
        notify("could not set the " .. name .. ": " .. tostring(err.message), vim.log.levels.ERROR)
        return cb(err)
      end
      notify(
        string.format(
          "%s set to %s; takes effect %s",
          name,
          found.label or tostring(found.value),
          M.effect_text(result and result.effect)
        )
      )
      pcall(vim.cmd.redrawstatus)
      cb(nil, result)
    end)
  end
  if key == "permission_mode" and found.value == "full_access" then
    pickers.confirm(
      "agentcode: full access lets the agent edit and run anything without asking. Switch?",
      function(yes)
        if yes then
          go()
        else
          cb({ message = "cancelled" })
        end
      end
    )
    return
  end
  go()
end

--- Sets a key to `value`, or asks for one among the session's choices.
---@param session agentcode.Session|nil
---@param key string
---@param value string|nil
---@param cb fun(err: table|nil, result: table|nil)|nil
function M.switch(session, key, value, cb)
  cb = cb or function() end
  local name = NAMES[key] or key
  if not session then
    notify("no session")
    return cb({ message = "no session" })
  end
  local choices = M.choices(session, key)
  if #choices == 0 then
    notify("this agent offers no " .. name .. " to choose", vim.log.levels.WARN)
    return cb({ message = "not offered" })
  end
  if value and value ~= "" then
    if value == "true" or value == "on" then
      value = true
    elseif value == "false" or value == "off" then
      value = false
    end
    return M.apply(session, key, value, cb)
  end
  local current = M.current(session, key)
  pickers.select(choices, {
    prompt = "agentcode: " .. name,
    format_item = function(c)
      local text = c.label
      if tostring(c.value) ~= c.label then
        text = text .. " (" .. tostring(c.value) .. ")"
      end
      if c.description then
        text = text .. " — " .. c.description
      end
      if current ~= nil and tostring(current) == tostring(c.value) then
        text = text .. " · current"
      end
      return text
    end,
  }, function(choice)
    if choice then
      M.apply(session, key, choice.value, cb)
    end
  end)
end

--- Completion: the values for a key in the current session.
---@param key string
---@return string[]
function M.complete(key)
  local session = require("agentcode.sessions").current()
  if not session then
    return {}
  end
  local out = {}
  for _, c in ipairs(M.choices(session, key)) do
    -- A value is typed back as an argument of :AgentCode: one with control
    -- characters or spaces cannot be, and is not offered (the picker of
    -- `:AgentCode model` without a value still lists it, visibly).
    local v = tostring(c.value)
    if not require("agentcode.text").has_control(v) and not v:find("%s") then
      out[#out + 1] = v
    end
  end
  return out
end

return M
