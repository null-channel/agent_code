-- Applying event payloads and item patches: the part of the reducer that
-- mirrors ac-protocol's Item::apply_patch, Item::apply_delta and
-- Session::apply_patch (packages/protocol/src/helpers.ts has the same rules)
-- and ac_client's mirror/apply.rs. Used by agentcode.state.

local M = {}

local FINAL = { completed = true, failed = true, cancelled = true }

--- True for `completed`, `failed` and `cancelled`; false for `in_progress` and
--- for a status this version does not know.
---@param status string|nil
---@return boolean
function M.is_final(status)
  return FINAL[status] == true
end

-- The common item fields; everything else is the kind's body.
local COMMON = {
  id = true,
  turn_id = true,
  parent_id = true,
  status = true,
  created_at = true,
  completed_at = true,
}

-- The members of a `session.updated` patch this version applies.
local SESSION_PATCH_KEYS = {
  "archived",
  "capabilities",
  "config",
  "error",
  "status",
  "title",
  "updated_at",
  "usage",
  "workspace",
}

--- Applies an `item.updated` patch in place. Returns false when the body's
--- kind differs from the item's.
---@param item table
---@param patch table
---@return boolean
function M.apply_item_patch(item, patch)
  if patch.body ~= nil then
    if type(patch.body) ~= "table" or patch.body.kind ~= item.kind then
      return false
    end
    for k in pairs(item) do
      if not COMMON[k] then
        item[k] = nil
      end
    end
    for k, v in pairs(patch.body) do
      if not COMMON[k] then
        item[k] = v
      end
    end
  end
  if patch.status ~= nil then
    item.status = patch.status
  end
  return true
end

--- Applies an `item.delta` in place. Returns false when the item has no
--- field for the channel.
---@param item table
---@param channel string
---@param text string
---@return boolean
function M.apply_item_delta(item, channel, text)
  if type(text) ~= "string" then
    return false
  end
  if channel == "text" and (item.kind == "agent_message" or item.kind == "reasoning") then
    item.text = (item.text or "") .. text
    return true
  end
  if channel == "output" and item.kind == "tool_call" then
    local content = item.content or {}
    for i = #content, 1, -1 do
      local block = content[i]
      if type(block) == "table" and block.type == "terminal" then
        block.output = (block.output or "") .. text
        return true
      end
    end
  end
  return false
end

--- Applies a `session.updated` patch in place: present members replace the
--- session's value, unknown members are ignored, and a new status other than
--- `error` drops `error`.
---@param session table
---@param patch table
function M.apply_session_patch(session, patch)
  if patch.status ~= nil and patch.status ~= "error" then
    session.error = nil
  end
  for _, key in ipairs(SESSION_PATCH_KEYS) do
    if patch[key] ~= nil then
      session[key] = patch[key]
    end
  end
end

-- Handlers by event type. Each returns "changed", "unchanged", "skipped",
-- "resync" or "wrong_session"; malformed data is skipped.
local handlers = {}

handlers["session.updated"] = function(self, d)
  if not self.session then
    return "unchanged"
  end
  M.apply_session_patch(self.session, d)
  self.changes.session = true
  return "changed"
end

local function turn_event(self, d)
  if type(d.turn) ~= "table" or type(d.turn.index) ~= "number" then
    return "skipped"
  end
  self:upsert_turn(d.turn)
  return "changed"
end
handlers["turn.started"] = turn_event
handlers["turn.completed"] = turn_event

handlers["turns.rewound"] = function(self, d)
  local ids = {}
  for _, id in ipairs(d.turn_ids or {}) do
    ids[id] = true
  end
  local result = "unchanged"
  for _, turn in ipairs(self.turns) do
    if ids[turn.id] then
      turn.rewound_at = d.rewound_at
      self.changes.turns[turn.id] = true
      result = "changed"
    end
  end
  return result
end

handlers["item.started"] = function(self, d)
  local item = d.item
  if type(item) ~= "table" or item.id == nil or item.turn_id == nil then
    return "skipped"
  end
  local held = self.items[item.id]
  if held and M.is_final(held.status) then
    return "unchanged"
  end
  self:upsert_item(item)
  return "changed"
end

handlers["item.completed"] = function(self, d)
  local item = d.item
  if type(item) ~= "table" or item.id == nil or item.turn_id == nil then
    return "skipped"
  end
  self:upsert_item(item)
  return "changed"
end

local function with_open_item(self, id, f)
  local item = self.items[id]
  if not item or M.is_final(item.status) then
    return "unchanged"
  end
  if f(item) then
    self.changes.items[id] = true
    return "changed"
  end
  return "unchanged"
end

handlers["item.delta"] = function(self, d)
  return with_open_item(self, d.item_id, function(item)
    return M.apply_item_delta(item, d.channel, d.text)
  end)
end

handlers["item.updated"] = function(self, d)
  if type(d.patch) ~= "table" then
    return "skipped"
  end
  return with_open_item(self, d.item_id, function(item)
    return M.apply_item_patch(item, d.patch)
  end)
end

local function request_event(self, d)
  if type(d.request) ~= "table" or d.request.id == nil then
    return "skipped"
  end
  self:upsert_request(d.request)
  return "changed"
end
handlers["request.opened"] = request_event
handlers["request.resolved"] = request_event

handlers["usage.updated"] = function(self, d)
  local turn = self:turn(d.turn_id)
  if not turn then
    return "unchanged"
  end
  turn.usage = d.usage
  self.changes.turns[turn.id] = true
  self.changes.session = true
  return "changed"
end

handlers["rate_limit.updated"] = function(self, d)
  if not self.session then
    return "unchanged"
  end
  self.session.rate_limit = d.info
  self.changes.session = true
  return "changed"
end

handlers["checkpoint.created"] = function(self, d)
  local turn = self:turn(d.turn_id)
  if not turn then
    return "unchanged"
  end
  turn.checkpoint = turn.checkpoint or {}
  if d.position == "before" then
    turn.checkpoint.before = d.checkpoint
  elseif d.position == "after" then
    turn.checkpoint.after = d.checkpoint
  else
    return "unchanged"
  end
  self.changes.turns[turn.id] = true
  return "changed"
end

-- The outcome of the session's last push, asked for or automatic.
handlers["workspace.pushed"] = function(self, d)
  if d.branch == nil then
    return "skipped"
  end
  self.last_push = d
  self.changes.session = true
  return "changed"
end

handlers["sync.lost"] = function(self)
  self.sync = "lost"
  self.changes.session = true
  return "resync"
end

for _, t in ipairs({
  "session.created",
  "session.changed",
  "session.deleted",
  "agent.changed",
  "project.changed",
}) do
  handlers[t] = function()
    return "wrong_session"
  end
end

---@param self agentcode.State
---@param type_ string
---@param data any
---@return string
function M.apply_payload(self, type_, data)
  local handler = handlers[type_]
  if not handler then
    return "skipped"
  end
  if type(data) ~= "table" then
    data = {}
  end
  return handler(self, data)
end

return M
