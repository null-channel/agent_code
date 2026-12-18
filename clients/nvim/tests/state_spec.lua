-- The reducer against every recorded scenario in fixtures/, plus the cases the
-- recordings do not contain (unknown event types and item kinds, gaps,
-- unknown subscribe modes).

local t = require("helpers")
local state = require("agentcode.state")

--- Feeds one client's received messages through a reducer for one session,
--- as fixtures/README.md "Using a transcript in a client test" describes, and
--- returns the final view and the views at checkpoint marks.
local function play(records, client, session_id)
  local s = state.new(session_id)
  local pending = {}
  local checkpoints = {}
  for _, r in ipairs(records) do
    if r.type == "message" and r.client == client then
      local msg = r.message
      if r.dir == "to_server" then
        if msg.id ~= nil and msg.method then
          pending[r.conn .. ":" .. tostring(msg.id)] =
            { method = msg.method, params = msg.params or {} }
        end
      elseif msg.method == "event" then
        s:apply_event(msg.params)
      elseif msg.id ~= nil then
        local key = r.conn .. ":" .. tostring(msg.id)
        local req = pending[key]
        pending[key] = nil
        if req and msg.result and req.params.session_id == session_id then
          if req.method == "session/subscribe" then
            s:apply_subscribe(msg.result)
          elseif req.method == "session/items" then
            s:apply_page(msg.result)
          end
        end
      end
    elseif r.type == "mark" and r.kind == "checkpoint" and r.client == client then
      checkpoints[r.name] = vim.deepcopy(s:view())
    end
  end
  return s:view(), checkpoints, s
end

for _, scenario in ipairs(t.scenarios()) do
  t.test("reducer: " .. scenario.name, function()
    local records = t.load_transcript(scenario.name)
    local views = t.read_json(t.fixtures_dir .. "/" .. scenario.views)
    t.ok(
      #views.views > 0 or scenario.name == "errors" or scenario.name == "server_feed",
      "no views"
    )
    for _, v in ipairs(views.views) do
      local final, checkpoints = play(records, v.client, v.session_id)
      local label = string.format("%s client %s session %s", scenario.name, v.client, v.session_id)
      for name, expected in pairs(v.checkpoints or {}) do
        t.ok(checkpoints[name] ~= nil, label .. ": no checkpoint " .. name)
        t.eq(checkpoints[name], expected, label .. " at " .. name)
      end
      t.eq(final, v.final, label .. " final")
    end
  end)
end

local SID = "ses_x"

local function snapshot(extra)
  return vim.tbl_extend("force", {
    mode = "snapshot",
    session = { id = SID, status = "idle", usage = {}, capabilities = {} },
    turns = { { id = "trn_1", index = 0, status = "running", usage = {} } },
    items = {},
    in_flight = {},
    requests = {},
    last_seq = 3,
    has_older = false,
  }, extra or {})
end

local function ev(seq, type_, data)
  return { scope = "session", session_id = SID, seq = seq, type = type_, data = data }
end

t.test("reducer: orphan detection indexes held turns once and sorts missing turns", function()
  local s = state.new(SID)
  local a = { id = "a", turn_id = "trn_2" }
  local b = { id = "b", turn_id = "trn_0" }
  s:apply_subscribe(snapshot({ items = { a, { id = "held", turn_id = "trn_1" }, b } }))
  local scans, turn = 0, s.turn
  s.turn = function(...)
    scans = scans + 1
    return turn(...)
  end
  t.eq(s:orphan_items(), { b, a })
  t.eq(scans, 0)
end)

t.test("reducer: unknown event types advance the cursor", function()
  local s = state.new(SID)
  s:apply_subscribe(snapshot())
  t.eq(s:apply_event(ev(4, "brand.new", { x = 1 })), "skipped")
  t.eq(s.cursor, 4)
  t.eq(s:apply_event(ev(nil, "other.ephemeral", {})), "skipped")
  t.eq(s.cursor, 4)
  t.eq(s.session.last_seq, 4)
end)

t.test("reducer: unknown item kinds are kept", function()
  local s = state.new(SID)
  s:apply_subscribe(snapshot())
  local item = {
    id = "itm_1",
    turn_id = "trn_1",
    kind = "hologram",
    status = "in_progress",
    created_at = "2026-01-01T00:00:01.000Z",
  }
  t.eq(s:apply_event(ev(4, "item.started", { item = item })), "changed")
  t.eq(
    s:apply_event(ev(nil, "item.delta", { item_id = "itm_1", channel = "text", text = "x" })),
    "unchanged"
  )
  t.eq(s:turn_items("trn_1")[1].kind, "hologram")
end)

t.test("reducer: an item for a completed turn is accepted", function()
  local s = state.new(SID)
  s:apply_subscribe(snapshot({
    turns = { { id = "trn_1", index = 0, status = "completed", usage = {} } },
  }))
  s:apply_event(ev(4, "item.started", {
    item = { id = "itm_9", turn_id = "trn_1", kind = "notice", status = "completed", text = "late" },
  }))
  t.eq(#s:turn_items("trn_1"), 1)
end)

t.test("reducer: a final item ignores item.started, deltas and updates", function()
  local s = state.new(SID)
  s:apply_subscribe(snapshot())
  local done =
    { id = "itm_1", turn_id = "trn_1", kind = "agent_message", status = "completed", text = "a" }
  s:apply_event(ev(4, "item.completed", { item = done }))
  s:apply_event(ev(5, "item.started", {
    item = {
      id = "itm_1",
      turn_id = "trn_1",
      kind = "agent_message",
      status = "in_progress",
      text = "",
    },
  }))
  s:apply_event(ev(nil, "item.delta", { item_id = "itm_1", channel = "text", text = "b" }))
  s:apply_event(
    ev(
      nil,
      "item.updated",
      { item_id = "itm_1", patch = { body = { kind = "agent_message", text = "z" } } }
    )
  )
  t.eq(s:item("itm_1").text, "a")
  t.eq(s.cursor, 5)
end)

t.test("reducer: a gap asks for a resubscribe and keeps the cursor", function()
  local s = state.new(SID)
  s:apply_subscribe(snapshot())
  t.eq(s:apply_event(ev(6, "turn.started", { turn = { id = "trn_2", index = 1 } })), "resync")
  t.eq(s.cursor, 3)
  t.eq(s.sync, { gap = { expected = 4, got = 6 } })
  t.eq(s:apply_event(ev(3, "turn.started", { turn = { id = "trn_2", index = 1 } })), "duplicate")
end)

t.test("reducer: an unknown subscribe mode asks for a fresh snapshot", function()
  local s = state.new(SID)
  t.eq(s:apply_subscribe({ mode = "teleport" }), "resync_full")
  t.eq(
    s:apply_subscribe({ mode = "replay", events = {}, in_flight = {}, last_seq = 2 }),
    "not_synced"
  )
end)

t.test("reducer: sync.lost marks the view lost until the replay", function()
  local s = state.new(SID)
  s:apply_subscribe(snapshot())
  t.eq(s:apply_event(ev(nil, "sync.lost", { reason = "slow" })), "resync")
  t.eq(s.sync, "lost")
  s:apply_subscribe({ mode = "replay", events = {}, in_flight = {}, last_seq = 3 })
  t.eq(s.sync, "synced")
end)

t.test("reducer: events before the first snapshot are ignored", function()
  local s = state.new(SID)
  t.eq(s:apply_event(ev(1, "turn.started", { turn = { id = "trn_1", index = 0 } })), "not_synced")
  t.eq(
    s:apply_event(ev(nil, "item.delta", { item_id = "x", channel = "text", text = "a" })),
    "not_synced"
  )
  t.eq(#s.turns, 0)
end)

t.test("reducer: events of another session are ignored", function()
  local s = state.new(SID)
  s:apply_subscribe(snapshot())
  local e = ev(4, "turn.started", { turn = { id = "trn_2", index = 1 } })
  e.session_id = "ses_other"
  t.eq(s:apply_event(e), "wrong_session")
  t.eq(s.cursor, 3)
end)

t.test("reducer: in-flight items slot in by creation time", function()
  local s = state.new(SID)
  s:apply_subscribe(snapshot({
    items = {
      {
        id = "a",
        turn_id = "trn_1",
        kind = "notice",
        status = "completed",
        created_at = "2026-01-01T00:00:01.000Z",
      },
      {
        id = "c",
        turn_id = "trn_1",
        kind = "notice",
        status = "completed",
        created_at = "2026-01-01T00:00:03.000Z",
      },
    },
    in_flight = {
      {
        id = "b",
        turn_id = "trn_1",
        kind = "agent_message",
        status = "in_progress",
        text = "",
        created_at = "2026-01-01T00:00:02.5Z",
      },
    },
  }))
  local ids = vim.tbl_map(function(i)
    return i.id
  end, s:turn_items("trn_1"))
  t.eq(ids, { "a", "b", "c" })
end)

t.test("reducer: rewound turns stay with rewound_at", function()
  local s = state.new(SID)
  s:apply_subscribe(snapshot())
  s:apply_event(
    ev(4, "turns.rewound", { turn_ids = { "trn_1" }, rewound_at = "2026-01-02T00:00:00.000Z" })
  )
  t.eq(s.turns[1].rewound_at, "2026-01-02T00:00:00.000Z")
end)

t.test("reducer: changes record what to redraw", function()
  local s = state.new(SID)
  s:apply_subscribe(snapshot())
  s:take_changes()
  s:apply_event(ev(4, "item.started", {
    item = {
      id = "itm_1",
      turn_id = "trn_1",
      kind = "agent_message",
      status = "in_progress",
      text = "",
    },
  }))
  local c = s:take_changes()
  t.ok(c.structure and c.items.itm_1)
  s:apply_event(ev(nil, "item.delta", { item_id = "itm_1", channel = "text", text = "hi" }))
  c = s:take_changes()
  t.ok(not c.structure and c.items.itm_1)
end)
