-- Pure pieces of the second pass: unified diffs, completion contexts,
-- prompt attachments, the statusline text, window options, the session
-- handle, pretty JSON; and the reconnect rules against a scripted bridge
-- (tests/fake_bridge.lua).

local t = require("helpers")
local client = require("agentcode.client")
local config = require("agentcode.config")
local patch = require("agentcode.patch")
local session_mod = require("agentcode.session")

local api = vim.api

table.insert(t.after_each, function()
  require("agentcode")._reset()
  config.set({})
end)

local function fake_bridge(scenario)
  return {
    vim.v.progpath,
    "--headless",
    "-u",
    "NONE",
    "-i",
    "NONE",
    "-l",
    t.tests_dir .. "/fake_bridge.lua",
    scenario,
  }
end

-- ---------------------------------------------------------------------------
-- Unified diffs

local UNIFIED = table.concat({
  "diff --git a/calc.lua b/calc.lua",
  "--- a/calc.lua",
  "+++ b/calc.lua",
  "@@ -1,4 +1,5 @@",
  " local M = {}",
  " ",
  "+-- adds",
  " function M.add(a, b)",
  "-  return a+b",
  "+  return a + b",
  "@@ -9,2 +9,0 @@",
  "-x",
  "-y",
  "",
}, "\n")

t.test("patch: hunks and the first changed line", function()
  local hunks = patch.hunks(UNIFIED)
  t.eq(#hunks, 2)
  t.eq(hunks[1].old, { "local M = {}", "", "function M.add(a, b)", "  return a+b" })
  t.eq(hunks[1].new, { "local M = {}", "", "-- adds", "function M.add(a, b)", "  return a + b" })
  t.eq(patch.first_line(UNIFIED), 3)
  t.eq(patch.first_line(""), 1)
end)

t.test("patch: reverse gives the older text back", function()
  local old = {
    "local M = {}",
    "",
    "function M.add(a, b)",
    "  return a+b",
    "end",
    "",
    "return M",
    "",
    "x",
    "y",
  }
  local new = {
    "local M = {}",
    "",
    "-- adds",
    "function M.add(a, b)",
    "  return a + b",
    "end",
    "",
    "return M",
    "",
  }
  t.eq((patch.reverse(new, UNIFIED)), old)
  -- An added file reverses to nothing, a deleted one to its lines.
  t.eq((patch.reverse({ "a", "b" }, "@@ -0,0 +1,2 @@\n+a\n+b\n")), {})
  t.eq((patch.reverse({}, "@@ -1,2 +0,0 @@\n-a\n-b\n")), { "a", "b" })
  -- No diff: unchanged.
  t.eq((patch.reverse({ "a" }, "")), { "a" })
  -- A diff that does not fit is an error, not a wrong file.
  local lines, err = patch.reverse({ "something else" }, "@@ -1 +1 @@\n-a\n+b\n")
  t.eq(lines, nil)
  t.ok(err:find("does not fit", 1, true))
end)

-- ---------------------------------------------------------------------------
-- Completion contexts

t.test("complete: what is completed at the cursor", function()
  local ctx = require("agentcode.ui.complete").context
  t.eq({ ctx("look at @src/ma", 15, 2) }, { "file", 9, "src/ma" })
  t.eq({ ctx("@", 1, 1) }, { "file", 1, "" })
  t.eq({ ctx("mail me@example", 15, 1) }, { nil, nil, nil }, "not after a word")
  t.eq({ ctx("/comp", 5, 1) }, { "command", 1, "comp" })
  t.eq({ ctx("/comp", 5, 2) }, { nil, nil, nil }, "slash commands only on the first line")
  t.eq({ ctx("a /comp", 7, 1) }, { nil, nil, nil }, "only at the start")
end)

-- ---------------------------------------------------------------------------
-- Prompt attachments

local function fake_session(send_err)
  local s = session_mod.new("ses_fake")
  s.sent = {}
  s.send = function(self, blocks, cb)
    self.sent[#self.sent + 1] = blocks
    vim.schedule(function()
      cb(send_err)
    end)
  end
  require("agentcode.sessions").by_id[s.id] = s
  require("agentcode.sessions").current_id = s.id
  return s
end

t.test("prompt: attachments and the text survive a failed send", function()
  t.capture_notify()
  local prompt = require("agentcode.ui.prompt")
  local s = fake_session({ code = -32004, message = "busy" })
  local buf = prompt.get_buf()
  prompt.attach({ type = "file", path = "a.lua" })
  prompt.add_mention("b.lua")
  api.nvim_buf_set_lines(buf, 0, -1, false, { "look at @b.lua" })
  local done
  prompt.send(nil, function(err)
    done = err
  end)
  t.eq(#prompt.attachments, 0, "cleared while sending")
  t.wait_for(function()
    return done ~= nil
  end)
  t.eq(s.sent[1], {
    { type = "file", path = "a.lua" },
    { type = "file", path = "b.lua" },
    { type = "text", text = "look at @b.lua" },
  }, "the mention's marker is not sent")
  t.eq(#prompt.attachments, 2, "attachments are back")
  t.eq(api.nvim_buf_get_lines(buf, 0, -1, false), { "look at @b.lua" }, "the text is back")
  t.eq(#t.notified("the prompt and its attachments are back"), 1)
end)

t.test("prompt: attachments can be removed before sending", function()
  local prompt = require("agentcode.ui.prompt")
  fake_session(nil)
  prompt.get_buf()
  prompt.attach({ type = "file", path = "a.lua" })
  prompt.attach({ type = "file", path = "a.lua" })
  t.eq(#prompt.attachments, 1, "the same block once")
  prompt.attach({ type = "diagnostics", path = "b.lua", entries = { {} } })
  t.contains(prompt.winbar(), "+@a.lua · +b.lua (1 diagnostics) · (ga removes)")
  local real = vim.ui.select
  vim.ui.select = function(items, _, on_choice)
    on_choice(items[1])
  end
  prompt.manage_attachments()
  vim.ui.select = real
  t.eq(#prompt.attachments, 1)
  t.eq(prompt.attachments[1].type, "diagnostics")
end)

t.test("context: diagnostics and the quickfix list as blocks", function()
  local context = require("agentcode.context")
  local dir = vim.fn.tempname()
  vim.fn.mkdir(dir, "p")
  local file = dir .. "/x.lua"
  vim.fn.writefile({ "a", "b", "c" }, file)
  vim.cmd.edit(file)
  local buf = api.nvim_get_current_buf()
  local ns = api.nvim_create_namespace("agentcode.test")
  vim.diagnostic.set(ns, buf, {
    { lnum = 2, col = 0, severity = vim.diagnostic.severity.WARN, message = "w", source = "lint" },
    { lnum = 0, col = 0, severity = vim.diagnostic.severity.ERROR, message = "e" },
  })
  t.eq(context.diagnostics(buf, dir), {
    type = "diagnostics",
    path = "x.lua",
    entries = {
      { line = 1, severity = "error", message = "e" },
      { line = 3, severity = "warning", message = "w", source = "lint" },
    },
  })
  vim.fn.setqflist({}, " ", {
    title = "build",
    items = {
      { filename = file, lnum = 2, text = "bad" },
      { filename = file, lnum = 3, text = "worse" },
    },
  })
  t.eq(context.quickfix(dir), {
    { type = "file", path = "x.lua", range = { start_line = 2, end_line = 3 } },
    { type = "text", text = "Quickfix list (build):\nx.lua:2: bad\nx.lua:3: worse" },
  })
  vim.diagnostic.reset(ns, buf)
  vim.cmd("bwipeout!")
  vim.fn.setqflist({}, "f")
end)

-- ---------------------------------------------------------------------------
-- Server text with newlines in one-line places

t.test("render: a title with a newline does not stop the session view", function()
  t.capture_notify()
  local s = fake_session(nil)
  s.state:apply_subscribe({
    mode = "snapshot",
    session = {
      id = s.id,
      agent_id = "mock",
      title = "two\nlines",
      status = "idle",
      capabilities = {},
    },
    turns = {},
    items = {},
    requests = {},
    in_flight = {},
    last_seq = 1,
  })
  local view = require("agentcode.ui.session").get(s)
  view:flush()
  t.eq(api.nvim_buf_get_lines(view.buf, 0, 1, false), { "# two⏎lines" })
  t.eq(#t.notified("redraw failed"), 0)

  local shown
  local real = vim.ui.select
  vim.ui.select = function(items, opts, cb)
    shown = { prompt = opts.prompt, item = opts.format_item(items[1]) }
    cb(nil)
  end
  require("agentcode.pickers").select({ { title = "a\nb" } }, {
    prompt = "pick\none",
    format_item = function(i)
      return i.title
    end,
  }, function() end)
  vim.ui.select = real
  t.eq(shown, { prompt = "pick⏎one", item = "a⏎b" })
end)

-- ---------------------------------------------------------------------------
-- Statusline and windows

t.test("statusline: safe in %{}, %{%%} and %! alike", function()
  local s = fake_session(nil)
  s.state:apply_subscribe({
    mode = "snapshot",
    session = {
      id = s.id,
      agent_id = "mock",
      status = "idle",
      usage = {
        context = { used = 120, size = 1000 },
        cost = { amount = 0.5, source = "reported" },
      },
      capabilities = {},
    },
    turns = {},
    items = {},
    requests = {},
    in_flight = {},
    last_seq = 1,
  })
  local ac = require("agentcode")
  _G.agentcode_test_stl = ac.statusline
  for _, fmt in ipairs({
    "%{v:lua.agentcode_test_stl()}",
    "%{%v:lua.agentcode_test_stl()%}",
    "%!v:lua.agentcode_test_stl()",
  }) do
    local shown = api.nvim_eval_statusline(fmt, {}).str
    t.eq(shown, "mock · idle · 12％ · $0.50", fmt)
  end
  t.eq(ac.statusline({ format = "plain" }), "mock · idle · 12% · $0.50")
  t.eq(
    api.nvim_eval_statusline("%{%v:lua.require'agentcode'.statusline({'format':'escaped'})%}", {}).str,
    "mock · idle · 12% · $0.50"
  )
  _G.agentcode_test_stl = nil
end)

t.test("windows: session window options do not leak to other buffers", function()
  local s = fake_session(nil)
  local session_ui = require("agentcode.ui.session")
  local view = session_ui.get(s)
  vim.cmd("new")
  local win = api.nvim_get_current_win()
  api.nvim_win_set_buf(win, view.buf)
  session_ui.setup_window(win)
  t.eq(vim.wo[win].foldmethod, "expr")
  t.eq(vim.wo[win].wrap, true)
  local other = api.nvim_create_buf(true, false)
  vim.wo[win].wrap = false -- the user's own setting for other buffers
  api.nvim_win_set_buf(win, other)
  t.eq(vim.wo[win].foldmethod, "manual", "foldmethod is back to the default")
  t.eq(vim.wo[win].foldexpr, "0")
  t.eq(vim.wo[win].number, vim.go.number)
  api.nvim_win_set_buf(win, view.buf)
  t.eq(vim.wo[win].foldmethod, "expr", "and the session buffer keeps its own")
  vim.cmd("close")
  pcall(api.nvim_buf_delete, other, { force = true })
end)

-- ---------------------------------------------------------------------------
-- The session handle and JSON

t.test("handle: calls wait for the session, then go to it", function()
  local handle = require("agentcode.handle")
  local h = handle.new()
  local got = {}
  local off = h:on("turn.completed", function(turn)
    got[#got + 1] = turn
  end)
  h:send("hello")
  t.eq(h:ready(), false)
  local s = session_mod.new("ses_handle")
  local sent = {}
  s.send = function(_, input)
    sent[#sent + 1] = input
  end
  h:resolve(nil, s)
  t.eq(sent, { "hello" })
  t.eq(h.id, "ses_handle", "fields read through")
  s:emit("turn.completed", { id = "trn_1" })
  t.eq(got, { { id = "trn_1" } })
  off()
  s:emit("turn.completed", { id = "trn_2" })
  t.eq(#got, 1, "the listener was removed")
  local failed = handle.new()
  failed:resolve({ message = "no" }, nil)
  failed:send("dropped")
  t.eq(failed.error.message, "no")
end)

t.test("json: pretty prints with sorted keys", function()
  local json = require("agentcode.json")
  t.eq(json.pretty({ b = 1, a = { 1, "x" }, c = vim.empty_dict(), d = {} }), {
    "{",
    '  "a": [',
    "    1,",
    '    "x"',
    "  ],",
    '  "b": 1,',
    '  "c": {},',
    '  "d": []',
    "}",
  })
end)

-- ---------------------------------------------------------------------------
-- Reconnects, against a scripted bridge

t.test("reconnect: a mutating call cut by a reconnect is retried once with the same key", function()
  t.capture_notify()
  config.set({ bridge = { cmd = fake_bridge("retry") } })
  local s = session_mod.new("ses_retry")
  local res
  client.call("turn/start", {
    session_id = s.id,
    input = { { type = "text", text = "hi" } },
    idempotency_key = "key-1",
  }, function(err, result)
    res = err or result
  end)
  t.wait_for(function()
    return res ~= nil
  end, "the retried call")
  t.eq(res, { key = "key-1", n = 2 })
end)

for _, scenario in ipairs({ "lost_subscribe", "late_error" }) do
  t.test(
    "reconnect: a subscribe in flight across a reconnect does not wait (" .. scenario .. ")",
    function()
      t.capture_notify()
      config.set({ bridge = { cmd = fake_bridge(scenario) } })
      local s = session_mod.new("ses_sub")
      s:subscribe()
      -- Well under the subscribe timeout (two minutes).
      t.wait_for(function()
        return s.state.sync == "synced"
      end, "the session to load after the reconnect", 5000)
      t.eq(s.state.cursor, 3)
      t.eq(s.subscribing, false)
    end
  )
end
