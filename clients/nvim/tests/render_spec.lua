-- The session buffer: text for several scenarios against expected files in
-- tests/expected/, incremental redraws against a fresh draw for every
-- scenario, folds, following the end, and coalescing a fast stream.
--
-- Set AGENTCODE_UPDATE_EXPECTED=1 to rewrite the expected files.

local t = require("helpers")
local session_mod = require("agentcode.session")
local session_ui = require("agentcode.ui.session")

local api = vim.api

table.insert(t.after_each, function()
  require("agentcode")._reset()
end)

--- A session fed by hand (no transport), with its view.
local function fake_session(id)
  require("agentcode").setup({ flush_ms = 10 })
  local s = session_mod.new(id)
  return s, session_ui.get(s)
end

--- Walks one client's records, calling `step(kind, payload)` for every
--- subscribe result ("subscribe"), page ("page") and event ("event"), and
--- `mark(name)` at its checkpoint marks.
local function walk(records, client, session_id, step, mark)
  local pending = {}
  for _, r in ipairs(records) do
    if r.type == "message" and r.client == client then
      local msg = r.message
      if r.dir == "to_server" then
        if msg.id ~= nil and msg.method then
          pending[r.conn .. ":" .. tostring(msg.id)] =
            { method = msg.method, params = msg.params or {} }
        end
      elseif msg.method == "event" then
        if msg.params.session_id == session_id then
          step("event", msg.params)
        end
      elseif msg.id ~= nil then
        local req = pending[r.conn .. ":" .. tostring(msg.id)]
        if req and msg.result and req.params.session_id == session_id then
          if req.method == "session/subscribe" then
            step("subscribe", msg.result)
          elseif req.method == "session/items" then
            step("page", msg.result)
          end
        end
      end
    elseif r.type == "mark" and r.kind == "checkpoint" and r.client == client and mark then
      mark(r.name)
    end
  end
end

local function apply(s, kind, payload)
  if kind == "subscribe" then
    s.state:apply_subscribe(payload)
  elseif kind == "page" then
    s.state:apply_page(payload)
  else
    s.state:apply_event(payload)
  end
end

--- The text a fresh view draws for a state.
local function fresh_lines(state)
  local s = session_mod.new(state.session_id .. "_fresh")
  s.state = state
  s.id = state.session_id
  local view = session_ui.new(s)
  local lines = view:lines()
  view:dispose()
  api.nvim_buf_delete(view.buf, { force = true })
  return lines
end

local function expected_path(name)
  return t.tests_dir .. "/expected/" .. name .. ".md"
end

local function check_expected(name, lines)
  local path = expected_path(name)
  if vim.env.AGENTCODE_UPDATE_EXPECTED == "1" then
    vim.fn.mkdir(vim.fn.fnamemodify(path, ":h"), "p")
    vim.fn.writefile(lines, path)
    return
  end
  t.ok(
    vim.fn.filereadable(path) == 1,
    "missing " .. path .. " (run with AGENTCODE_UPDATE_EXPECTED=1)"
  )
  t.eq(lines, vim.fn.readfile(path), name)
end

for _, scenario in ipairs(t.scenarios()) do
  t.test("render: " .. scenario.name .. " redrawn step by step equals a fresh draw", function()
    local records = t.load_transcript(scenario.name)
    local views = t.read_json(t.fixtures_dir .. "/" .. scenario.views).views
    for _, v in ipairs(views) do
      local s, view = fake_session(v.session_id)
      walk(records, v.client, v.session_id, function(kind, payload)
        apply(s, kind, payload)
        view:flush()
      end)
      t.eq(view:lines(), fresh_lines(s.state), scenario.name .. " " .. v.client)
      require("agentcode")._reset()
    end
  end)
end

-- Scenario, checkpoint (nil for the end), expected file.
local GOLDEN = {
  { "plain_reply", nil, "plain_reply" },
  { "reasoning_reply", nil, "reasoning_reply" },
  { "tool_diff", nil, "tool_diff" },
  { "command_output", nil, "command_output" },
  { "plan", nil, "plan" },
  { "subagent", nil, "subagent" },
  { "permission_allowed", "request_open", "permission_open" },
  { "permission_denied", nil, "permission_denied" },
  { "question", "request_open", "question_open" },
  { "question", nil, "question_answered" },
  { "failed_turn", nil, "failed_turn" },
  { "revert", nil, "revert" },
  { "paging", "snapshot", "paging_snapshot" },
}

for _, g in ipairs(GOLDEN) do
  local scenario, checkpoint, file = g[1], g[2], g[3]
  t.test("render: " .. file .. " text", function()
    local records = t.load_transcript(scenario)
    local v = t.read_json(t.fixtures_dir .. "/" .. scenario .. ".view.json").views
    local first = v[#v]
    if scenario ~= "paging" then
      first = v[1]
    end
    local s, view = fake_session(first.session_id)
    local captured
    walk(records, first.client, first.session_id, function(kind, payload)
      apply(s, kind, payload)
    end, function(name)
      if name == checkpoint then
        view:flush()
        captured = view:lines()
      end
    end)
    view:flush()
    check_expected(file, captured or view:lines())
  end)
end

local SID = "ses_r"

local function snapshot(items, turns)
  return {
    mode = "snapshot",
    session = {
      id = SID,
      agent_id = "mock",
      title = "T",
      status = "running",
      usage = {},
      capabilities = {},
    },
    turns = turns or { { id = "trn_1", index = 0, status = "running", usage = {} } },
    items = items or {},
    in_flight = {},
    requests = {},
    last_seq = 1,
    has_older = false,
  }
end

local function ev(seq, type_, data)
  return { scope = "session", session_id = SID, seq = seq, type = type_, data = data }
end

local function open_in_window(view)
  vim.cmd("enew")
  api.nvim_win_set_buf(0, view.buf)
  session_ui.setup_window(0)
  return api.nvim_get_current_win()
end

t.test("render: an unknown item kind is a neutral placeholder", function()
  local s, view = fake_session(SID)
  s.state:apply_subscribe(snapshot({
    { id = "itm_1", turn_id = "trn_1", kind = "hologram", status = "completed", created_at = "x" },
  }))
  view:flush()
  t.contains(view:lines(), "· hologram (not shown by this version)")
end)

t.test("render: reasoning and tool details are folded", function()
  local s, view = fake_session(SID)
  s.state:apply_subscribe(snapshot({
    {
      id = "itm_1",
      turn_id = "trn_1",
      kind = "reasoning",
      status = "completed",
      text = "a\nb\nc",
      summarized = false,
    },
    {
      id = "itm_2",
      turn_id = "trn_1",
      kind = "tool_call",
      status = "completed",
      tool = { kind = "execute", name = "bash", title = "Run tests" },
      locations = {},
      content = {
        {
          type = "terminal",
          command = "make test",
          output = "ok\n",
          exit_code = 0,
          truncated = false,
        },
      },
    },
  }))
  view:flush()
  local win = open_in_window(view)
  local lines = view:lines()
  local function row_of(text)
    for i, l in ipairs(lines) do
      if l == text then
        return i
      end
    end
    error("no line " .. text)
  end
  api.nvim_win_call(win, function()
    vim.cmd("normal! zx")
    t.eq(vim.fn.foldclosed(row_of("∴ Thinking")), -1, "the reasoning header is visible")
    t.ok(vim.fn.foldclosed(row_of("> a")) > 0, "the reasoning text is folded")
    t.eq(vim.fn.foldclosed(row_of("$ Run tests ✓")), -1, "the tool line is visible")
    t.ok(vim.fn.foldclosed(row_of("$ make test")) > 0, "the tool output is folded")
  end)
end)

t.test("render: item edits refresh tracked blocks without walking the history", function()
  local s, view = fake_session(SID)
  local snap = snapshot({
    { id = "a", turn_id = "trn_1", kind = "reasoning", status = "in_progress", text = "a" },
    { id = "b", turn_id = "trn_1", kind = "agent_message", status = "in_progress", text = "b" },
  })
  snap.requests = {
    { id = "r", kind = "permission", status = "open", item_id = "a", turn_id = "trn_1" },
  }
  snap.has_older = true
  s.state:apply_subscribe(snap)
  view:flush()
  local scans, turn_items = 0, s.state.turn_items
  s.state.turn_items = function(...)
    scans = scans + 1
    return turn_items(...)
  end
  s.state:apply_event(ev(2, "session.updated", { title = "Updated" }))
  for _, id in ipairs({ "a", "b" }) do
    s.state:apply_event(ev(nil, "item.delta", { item_id = id, channel = "text", text = "\nmore" }))
  end
  view:flush()
  t.eq(scans, 0)
  s.state.turn_items = turn_items
  t.eq(view:lines(), fresh_lines(s.state))
end)

t.test("render: an item replacement can move a request placed by time", function()
  local s, view = fake_session(SID)
  local item = {
    id = "a",
    turn_id = "trn_1",
    kind = "agent_message",
    status = "in_progress",
    text = "a",
    created_at = "2026-01-01T00:00:01Z",
  }
  local snap = snapshot({ item })
  snap.requests = {
    {
      id = "r",
      kind = "permission",
      status = "open",
      turn_id = "trn_1",
      created_at = "2026-01-01T00:00:02Z",
    },
  }
  s.state:apply_subscribe(snap)
  view:flush()
  t.eq(view.blocks[#view.blocks].key, "req:r")
  local done =
    vim.tbl_extend("force", item, { status = "completed", created_at = "2026-01-01T00:00:03Z" })
  s.state:apply_event(ev(2, "item.completed", { item = done }))
  view:flush()
  t.eq(view.blocks[#view.blocks].key, "item:a")
  t.eq(view:lines(), fresh_lines(s.state))
end)

t.test("render: a fast stream is coalesced into few buffer updates", function()
  local s, view = fake_session(SID)
  s.state:apply_subscribe(snapshot())
  view:flush()
  s:on_event(ev(2, "item.started", {
    item = {
      id = "itm_1",
      turn_id = "trn_1",
      kind = "agent_message",
      status = "in_progress",
      text = "",
      created_at = "x",
    },
  }))
  t.wait_for(function()
    return not view.scheduled
  end)
  local tick = api.nvim_buf_get_changedtick(view.buf)
  local flushes = view.flushes
  local expected = {}
  for i = 1, 2000 do
    local piece = (i % 50 == 0) and "\n" or ("w" .. i .. " ")
    expected[#expected + 1] = piece
    s:on_event(ev(nil, "item.delta", { item_id = "itm_1", channel = "text", text = piece }))
  end
  t.wait_for(function()
    return not view.scheduled
  end)
  local updates = api.nvim_buf_get_changedtick(view.buf) - tick
  t.ok(view.flushes - flushes <= 2, "flushes: " .. (view.flushes - flushes))
  t.ok(updates <= 6, "buffer updates: " .. updates)
  local text = table.concat(expected)
  t.contains(view:lines(), vim.split(text, "\n", { plain = true })[1])
  t.eq(view:lines(), fresh_lines(s.state))
end)

t.test("render: the view follows the end only while the cursor is there", function()
  local s, view = fake_session(SID)
  local items = {}
  for i = 1, 60 do
    items[i] = {
      id = "itm_" .. i,
      turn_id = "trn_1",
      kind = "agent_message",
      status = "completed",
      text = "line " .. i,
      created_at = "x",
    }
  end
  s.state:apply_subscribe(snapshot(items))
  view:flush()
  local win = open_in_window(view)
  api.nvim_win_set_cursor(win, { api.nvim_buf_line_count(view.buf), 0 })
  s.state:apply_event(ev(2, "item.completed", {
    item = {
      id = "itm_new",
      turn_id = "trn_1",
      kind = "agent_message",
      status = "completed",
      text = "new",
    },
  }))
  view:flush()
  t.eq(api.nvim_win_get_cursor(win)[1], api.nvim_buf_line_count(view.buf), "follows")
  api.nvim_win_set_cursor(win, { 3, 0 })
  s.state:apply_event(ev(3, "item.completed", {
    item = {
      id = "itm_new2",
      turn_id = "trn_1",
      kind = "agent_message",
      status = "completed",
      text = "newer",
    },
  }))
  view:flush()
  t.eq(api.nvim_win_get_cursor(win)[1], 3, "left alone after scrolling up")
end)

t.test("render: the user cannot edit the session buffer", function()
  local s, view = fake_session(SID)
  s.state:apply_subscribe(snapshot())
  view:flush()
  t.eq(vim.bo[view.buf].modifiable, false)
  t.eq(vim.bo[view.buf].filetype, "markdown")
  t.eq(vim.bo[view.buf].buftype, "nofile")
  local ok = pcall(api.nvim_buf_set_lines, view.buf, 0, 0, false, { "x" })
  t.eq(ok, false)
end)

t.test("render: each item owns a tracked line range", function()
  local s, view = fake_session(SID)
  s.state:apply_subscribe(snapshot({
    {
      id = "itm_1",
      turn_id = "trn_1",
      kind = "agent_message",
      status = "completed",
      text = "one\ntwo",
      created_at = "x",
    },
    {
      id = "itm_2",
      turn_id = "trn_1",
      kind = "agent_message",
      status = "completed",
      text = "three",
      created_at = "x",
    },
  }))
  view:flush()
  local lines = view:lines()
  for row = 0, #lines - 1 do
    local b = view:block_at(row)
    if lines[row + 1] == "one" or lines[row + 1] == "two" then
      t.eq(b.key, "item:itm_1")
    elseif lines[row + 1] == "three" then
      t.eq(b.key, "item:itm_2")
    end
  end
end)

t.test("render: a question with an empty option list reads as free text", function()
  local render = require("agentcode.ui.render")
  local block = render.request({
    id = "req_1",
    kind = "question",
    status = "open",
    question = { questions = { { id = "q", text = "Why?", options = {} } } },
  })
  t.contains(block.lines, "(free text)")
end)
