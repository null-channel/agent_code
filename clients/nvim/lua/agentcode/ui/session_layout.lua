-- Session buffer layout. Defer rendering until the view knows which blocks changed.
local render = require("agentcode.ui.render")
local ts_key = require("agentcode.state").ts_key

local M = {}

local function item_depth(st, item)
  local depth, seen = 0, {}
  local parent = item.parent_id
  while parent and depth < 4 and not seen[parent] do
    seen[parent] = true
    local p = st:item(parent)
    if not p then
      break
    end
    depth = depth + 1
    parent = p.parent_id
  end
  return depth
end

--- Build the ordered block list, or only the blocks to refresh when the
--- layout is unchanged. The header, older hint and open requests also show
--- local state that can change independently of the reducer.
---@param session agentcode.Session
---@param edits table<string,true>|nil item ids to redraw in place
---@return {key: string, render: fun(): table}[]
function M.desired(session, edits)
  local st = session.state
  local client = require("agentcode.client")
  local agent = st.session and st.session.agent_id
  local out = {}
  local function add(key, fn)
    out[#out + 1] = { key = key, render = fn }
  end
  add("header", function()
    local conn = client.is_disconnected() and "reconnecting" or nil
    -- A session on another computer says which, and when that computer
    -- is not connected, says so in place of its status.
    local machines = require("agentcode.machines")
    local mid = session.unavailable or machines.of_session(session)
    local where
    if mid then
      where = "on " .. machines.name(mid)
      if not conn and (session.unavailable or not machines.connected(mid)) then
        conn = machines.name(mid) .. " is not connected"
      end
    end
    return render.header(st, conn, where)
  end)
  if st.has_older then
    add("older", function()
      return render.older(st)
    end)
  end
  local by_item, by_turn, placed = {}, {}, {}
  local function add_request(r)
    placed[r.id] = true
    add("req:" .. r.id, function()
      return render.request(r, {
        answering = session.answering[r.id],
        item = r.item_id and st:item(r.item_id) or nil,
      })
    end)
  end
  local function add_item(item)
    add("item:" .. item.id, function()
      return render.item(item, { agent = agent, depth = item_depth(st, item) })
    end)
    for _, r in ipairs(by_item[item.id] or {}) do
      add_request(r)
    end
  end
  if edits then
    for id in pairs(edits) do
      add_item(st:item(id))
    end
    for _, r in ipairs(st:open_requests()) do
      add_request(r)
    end
    return out
  end
  for _, r in ipairs(st.requests) do
    if r.status == "open" and render.async_question(r) then
      -- Leave it unplaced until the end, just above the prompt. Once closed,
      -- its record goes back beside the message that asked it.
    elseif r.item_id and st:item(r.item_id) then
      by_item[r.item_id] = by_item[r.item_id] or {}
      table.insert(by_item[r.item_id], r)
    elseif r.turn_id then
      by_turn[r.turn_id] = by_turn[r.turn_id] or {}
      table.insert(by_turn[r.turn_id], r)
    end
  end
  local waiting = {}
  for _, r in ipairs(st:open_requests()) do
    if r.turn_id and not render.async_question(r) then
      waiting[r.turn_id] = true
    end
  end
  for _, turn in ipairs(st.turns) do
    add("turn:" .. turn.id, function()
      return render.turn(turn, { waiting = waiting[turn.id] })
    end)
    -- A request not about an item goes where it happened among the items.
    local loose, next_loose = by_turn[turn.id] or {}, 1
    for _, item in ipairs(st:turn_items(turn.id)) do
      while loose[next_loose] and ts_key(loose[next_loose].created_at) < ts_key(item.created_at) do
        add_request(loose[next_loose])
        next_loose = next_loose + 1
      end
      add_item(item)
    end
    for i = next_loose, #loose do
      if not placed[loose[i].id] then
        add_request(loose[i])
      end
    end
  end
  for _, item in ipairs(st:orphan_items()) do
    add_item(item)
  end
  for _, r in ipairs(st.requests) do
    if not placed[r.id] then
      add_request(r)
    end
  end
  return out
end

--- Blocks to refresh while reconciling a full layout.
function M.dirty(st, changes)
  local dirty = {}
  for id in pairs(changes.items) do
    dirty["item:" .. id] = true
  end
  for id in pairs(changes.turns) do
    dirty["turn:" .. id] = true
  end
  for id in pairs(changes.requests) do
    dirty["req:" .. id] = true
    -- The turn's heading says whether it waits for an answer.
    local r = st:request(id)
    if r and r.turn_id then
      dirty["turn:" .. r.turn_id] = true
    end
  end
  for _, r in ipairs(st:open_requests()) do
    dirty["req:" .. r.id] = true
  end
  dirty.header = true
  dirty.older = true
  return dirty
end

return M
