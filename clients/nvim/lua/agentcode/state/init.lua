-- The session reducer: turns a `session/subscribe` result, then events and
-- `session/items` pages, into a complete view of one session. No UI code.
--
-- It follows the rules of `ac_client::SessionMirror` (docs/protocol.md
-- sections 7 and 8, fixtures/README.md "View files"), and is tested against
-- every scenario in fixtures/.
--
-- Values are decoded JSON (see agentcode.json): an absent field and a JSON
-- null are both nil. Nothing here ever compares against vim.NIL.

local M = {}

---@class agentcode.Changes
---@field items table<string, true> items whose content changed
---@field turns table<string, true> turns whose fields changed
---@field requests table<string, true> requests that were added or changed
---@field session boolean session fields, status, usage or sync changed
---@field structure boolean the order of turns, items or requests changed
---@field reset boolean everything was replaced (a snapshot)

---@return agentcode.Changes
local function no_changes()
  return {
    items = {},
    turns = {},
    requests = {},
    session = false,
    structure = false,
    reset = false,
  }
end

local apply = require("agentcode.state.apply")

M.is_final = apply.is_final
M.apply_item_patch = apply.apply_item_patch
M.apply_item_delta = apply.apply_item_delta
M.apply_session_patch = apply.apply_session_patch

--- A sortable key for an RFC 3339 timestamp: the date and time, then the
--- fraction padded to nine digits, so "…05.5Z" sorts after "…05.123Z".
---@param ts string|nil
---@return string
local function ts_key(ts)
  if type(ts) ~= "string" then
    return ""
  end
  local base, frac = ts:match("^(%d+%-%d+%-%d+T%d+:%d+:%d+)%.?(%d*)")
  if not base then
    return ts
  end
  return base .. "." .. (frac .. "000000000"):sub(1, 9)
end
M.ts_key = ts_key

---@class agentcode.State
---@field session_id string
---@field session table|nil
---@field turns table[] held turns, by index
---@field order table<string, string[]> item ids per turn id, in display order
---@field items table<string, table> held items by id
---@field requests table[] held requests, in arrival order
---@field cursor integer|nil the last durable seq applied
---@field has_older boolean
---@field sync string|table "empty", "synced", "lost" or {gap={expected,got}}
---@field changes agentcode.Changes
---@field last_push table|nil the last `workspace.pushed` data
local State = {}
State.__index = State

--- A new, empty reducer for one session.
---@param session_id string
---@return agentcode.State
function M.new(session_id)
  return setmetatable({
    session_id = session_id,
    session = nil,
    turns = {},
    order = {},
    items = {},
    requests = {},
    cursor = nil,
    has_older = false,
    sync = "empty",
    changes = no_changes(),
  }, State)
end

--- Returns what changed since the last call and starts a new record.
---@return agentcode.Changes
function State:take_changes()
  local c = self.changes
  self.changes = no_changes()
  return c
end

-- ---------------------------------------------------------------------------
-- Lookups

---@param id string
---@return table|nil turn, integer|nil index
function State:turn(id)
  for i, t in ipairs(self.turns) do
    if t.id == id then
      return t, i
    end
  end
  return nil, nil
end

---@param id string
---@return table|nil
function State:item(id)
  return self.items[id]
end

---@param id string
---@return table|nil
function State:request(id)
  for _, r in ipairs(self.requests) do
    if r.id == id then
      return r
    end
  end
  return nil
end

--- The items of a turn, in display order.
---@param turn_id string
---@return table[]
function State:turn_items(turn_id)
  local out = {}
  for _, id in ipairs(self.order[turn_id] or {}) do
    local item = self.items[id]
    if item then
      out[#out + 1] = item
    end
  end
  return out
end

--- Items whose turn is not held, grouped by turn id in sorted order.
---@return table[]
function State:orphan_items()
  local held, turn_ids = {}, {}
  for _, turn in ipairs(self.turns) do
    held[turn.id] = true
  end
  for turn_id in pairs(self.order) do
    if not held[turn_id] then
      turn_ids[#turn_ids + 1] = turn_id
    end
  end
  table.sort(turn_ids)
  local out = {}
  for _, turn_id in ipairs(turn_ids) do
    vim.list_extend(out, self:turn_items(turn_id))
  end
  return out
end

--- The requests still open, in arrival order.
---@return table[]
function State:open_requests()
  local out = {}
  for _, r in ipairs(self.requests) do
    if r.status == "open" then
      out[#out + 1] = r
    end
  end
  return out
end

--- The latest running turn, if any.
---@return table|nil
function State:running_turn()
  for i = #self.turns, 1, -1 do
    if self.turns[i].status == "running" then
      return self.turns[i]
    end
  end
  return nil
end

--- The session's capabilities; an empty table before the first snapshot.
---@return table
function State:capabilities()
  return (self.session and self.session.capabilities) or {}
end

--- The id of the oldest item held, for paging back with `before_item`.
---@return string|nil
function State:oldest_item()
  for _, t in ipairs(self.turns) do
    local ids = self.order[t.id]
    if ids and ids[1] then
      return ids[1]
    end
  end
  return nil
end

--- Params for the next `session/items` page, or nil when nothing is older.
---@param limit integer|nil
---@return table|nil
function State:older_page_params(limit)
  if not self.has_older then
    return nil
  end
  local params = { session_id = self.session_id, limit = limit }
  local oldest = self:oldest_item()
  if oldest then
    params.before_item = oldest
  elseif self.turns[1] then
    params.before_turn = self.turns[1].id
  else
    return nil
  end
  return params
end

-- ---------------------------------------------------------------------------
-- Mutation helpers

function State:set_cursor(seq)
  self.cursor = seq
  if self.session then
    self.session.last_seq = seq
  end
end

function State:upsert_turn(turn)
  local lo, hi = 1, #self.turns
  while lo <= hi do
    local mid = math.floor((lo + hi) / 2)
    local idx = self.turns[mid].index
    if idx == turn.index then
      self.turns[mid] = turn
      self.changes.turns[turn.id] = true
      return
    elseif idx < turn.index then
      lo = mid + 1
    else
      hi = mid - 1
    end
  end
  table.insert(self.turns, lo, turn)
  self.changes.turns[turn.id] = true
  self.changes.structure = true
end

local function remove_value(list, value)
  for i, v in ipairs(list) do
    if v == value then
      table.remove(list, i)
      return
    end
  end
end

function State:upsert_item(item)
  local id, turn_id = item.id, item.turn_id
  local old = self.items[id]
  self.items[id] = item
  self.changes.items[id] = true
  if old and old.turn_id == turn_id then
    -- A request with no item is placed among the items by creation time.
    if old.created_at ~= item.created_at then
      self.changes.structure = true
    end
    return
  end
  if old and self.order[old.turn_id] then
    remove_value(self.order[old.turn_id], id)
  end
  local list = self.order[turn_id] or {}
  self.order[turn_id] = list
  list[#list + 1] = id
  self.changes.structure = true
end

--- Inserts an in-progress item after the items of its turn created no later
--- than it; replaces the held copy when there is one.
function State:insert_in_flight(item)
  if self.items[item.id] then
    self:upsert_item(item)
    return
  end
  local list = self.order[item.turn_id] or {}
  self.order[item.turn_id] = list
  local key = ts_key(item.created_at)
  local pos = 1
  for i = #list, 1, -1 do
    local held = self.items[list[i]]
    if held and ts_key(held.created_at) <= key then
      pos = i + 1
      break
    end
  end
  table.insert(list, pos, item.id)
  self.items[item.id] = item
  self.changes.items[item.id] = true
  self.changes.structure = true
end

function State:upsert_request(request)
  for i, r in ipairs(self.requests) do
    if r.id == request.id then
      self.requests[i] = request
      self.changes.requests[request.id] = true
      return
    end
  end
  self.requests[#self.requests + 1] = request
  self.changes.requests[request.id] = true
  self.changes.structure = true
end

-- ---------------------------------------------------------------------------
-- Subscribe results, events and pages

--- Applies a `session/subscribe` result. Returns "changed", "not_synced" (a
--- replay before any snapshot), "resync" (subscribe again with the cursor) or
--- "resync_full" (subscribe again without `after_seq`: an unknown mode).
---@param result table
---@return string
function State:apply_subscribe(result)
  if type(result) ~= "table" then
    return "resync_full"
  end
  if result.mode == "snapshot" then
    return self:apply_snapshot(result)
  elseif result.mode == "replay" then
    return self:apply_replay(result)
  end
  return "resync_full"
end

---@param s table
---@return string
function State:apply_snapshot(s)
  local session = vim.deepcopy(s.session or {})
  session.last_seq = s.last_seq
  self.session = session
  self.turns = {}
  for _, turn in ipairs(s.turns or {}) do
    self:upsert_turn(turn)
  end
  self.order = {}
  self.items = {}
  for _, item in ipairs(s.items or {}) do
    self:upsert_item(item)
  end
  for _, item in ipairs(s.in_flight or {}) do
    self:insert_in_flight(item)
  end
  self.requests = {}
  for _, r in ipairs(s.requests or {}) do
    self.requests[#self.requests + 1] = r
  end
  self.cursor = s.last_seq
  self.has_older = s.has_older == true
  self.sync = "synced"
  self.changes = no_changes()
  self.changes.reset = true
  self.changes.structure = true
  self.changes.session = true
  return "changed"
end

---@param r table
---@return string
function State:apply_replay(r)
  if self.cursor == nil then
    return "not_synced"
  end
  if self.sync == "lost" then
    self.sync = "synced"
  end
  for _, ev in ipairs(r.events or {}) do
    if self:apply_event(ev) == "resync" then
      return "resync"
    end
  end
  for _, item in ipairs(r.in_flight or {}) do
    self:insert_in_flight(item)
  end
  if type(r.last_seq) == "number" and r.last_seq > self.cursor then
    self:set_cursor(r.last_seq)
  end
  self.sync = "synced"
  self.changes.session = true
  return "changed"
end

---@param seq integer
---@return string|nil
function State:check_seq(seq)
  if self.cursor == nil then
    return "not_synced"
  end
  if seq <= self.cursor then
    return "duplicate"
  end
  if seq > self.cursor + 1 then
    self.sync = { gap = { expected = self.cursor + 1, got = seq } }
    self.changes.session = true
    return "resync"
  end
  return nil
end

--- Applies one event (the params of an `event` notification). Returns
--- "changed", "unchanged", "duplicate", "skipped" (an unknown type: the
--- cursor still advances), "resync" (subscribe again with the cursor),
--- "not_synced" or "wrong_session".
---@param ev table
---@return string
function State:apply_event(ev)
  if type(ev) ~= "table" or ev.session_id ~= self.session_id then
    return "wrong_session"
  end
  local seq = ev.seq
  if type(seq) == "number" then
    local early = self:check_seq(seq)
    if early then
      return early
    end
  elseif self.cursor == nil then
    return "not_synced"
  end
  local applied = self:apply_payload(ev.type, ev.data)
  if type(seq) == "number" then
    self:set_cursor(seq)
  end
  return applied
end

--- Advances the cursor past an event this reducer cannot read.
---@param seq integer|nil
---@return string
function State:skip(seq)
  if type(seq) ~= "number" then
    return "skipped"
  end
  local early = self:check_seq(seq)
  if early then
    return early
  end
  self:set_cursor(seq)
  return "skipped"
end

---@param type_ string
---@param data any
---@return string
function State:apply_payload(type_, data)
  return apply.apply_payload(self, type_, data)
end

--- Applies a `session/items` page: older turns, items and requests go before
--- what is held; what is held already wins.
---@param page table
---@return string
function State:apply_page(page)
  for _, turn in ipairs(page.turns or {}) do
    if not self:turn(turn.id) then
      self:upsert_turn(turn)
    end
  end
  local older, turn_order = {}, {}
  for _, item in ipairs(page.items or {}) do
    if not self.items[item.id] then
      if not older[item.turn_id] then
        older[item.turn_id] = {}
        turn_order[#turn_order + 1] = item.turn_id
      end
      table.insert(older[item.turn_id], item.id)
      self.items[item.id] = item
      self.changes.items[item.id] = true
    end
  end
  for _, turn_id in ipairs(turn_order) do
    local ids = older[turn_id]
    vim.list_extend(ids, self.order[turn_id] or {})
    self.order[turn_id] = ids
  end
  local requests = {}
  for _, r in ipairs(page.requests or {}) do
    if not self:request(r.id) then
      requests[#requests + 1] = r
    end
  end
  vim.list_extend(requests, self.requests)
  self.requests = requests
  self.has_older = page.has_older == true
  self.changes.structure = true
  self.changes.session = true
  return "changed"
end

-- ---------------------------------------------------------------------------
-- The view, in the shape of fixtures/<scenario>.view.json

--- The whole state as a plain table shaped like a view in the fixtures' view
--- files. Shares tables with the state; do not mutate.
---@return table
function State:view()
  local turns = {}
  for _, t in ipairs(self.turns) do
    turns[#turns + 1] = { turn = t, items = self:turn_items(t.id) }
  end
  local open = {}
  for _, r in ipairs(self:open_requests()) do
    open[#open + 1] = r.id
  end
  return {
    session_id = self.session_id,
    sync = self.sync,
    last_seq = self.cursor,
    has_older = self.has_older,
    status = self.session and self.session.status,
    usage = self.session and self.session.usage,
    session = self.session,
    turns = turns,
    orphan_items = self:orphan_items(),
    requests = self.requests,
    open_requests = open,
  }
end

return M
