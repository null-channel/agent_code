-- The plugin end to end: commands, panel, prompt and requests, with the
-- fixture replayer standing in for the bridge. Each test replays a recorded
-- scenario with a `project/list` exchange added, because the plugin looks
-- the project up before creating a session.

local t = require("helpers")
local ac = require("agentcode")
local client = require("agentcode.client")
local config = require("agentcode.config")
local panel = require("agentcode.ui.panel")
local projects = require("agentcode.projects")
local prompt = require("agentcode.ui.prompt")
local session_mod = require("agentcode.session")
local session_ui = require("agentcode.ui.session")

local api = vim.api

local real_call = client.call
local real_select, real_input = vim.ui.select, vim.ui.input
local calls = {}
local start_dir = vim.fn.getcwd()

table.insert(t.after_each, function()
  client.call = real_call
  vim.ui.select, vim.ui.input = real_select, real_input
  ac._reset()
  vim.cmd("silent! only")
  vim.cmd.cd(start_dir)
  config.set({})
end)

--- Records every call the plugin makes.
local function spy()
  calls = {}
  client.call = function(method, params, cb, opts)
    table.insert(calls, { method = method, params = vim.deepcopy(params) })
    return real_call(method, params, cb, opts)
  end
end

local function calls_to(method)
  local out = {}
  for _, c in ipairs(calls) do
    if c.method == method then
      out[#out + 1] = c
    end
  end
  return out
end

--- Replays a scenario as the bridge, in a fresh project directory.
local function start(name, opts)
  opts = opts or {}
  t.capture_notify()
  local dir = vim.fn.tempname()
  vim.fn.mkdir(dir, "p")
  vim.cmd.cd(dir)
  local root = projects.normalize(dir)
  local path = t.write_transcript(t.with_project_list(name, root, opts))
  ac.setup({ bridge = { cmd = t.replay_cmd(path) }, default_agent = "mock", flush_ms = 10 })
  spy()
  return dir
end

--- `:AgentCode new` and wait for the session.
local function new_session()
  vim.cmd("AgentCode new")
  t.wait_for(function()
    local s = ac.current()
    return s and s.state.sync == "synced"
  end, "the session to open")
  return ac.current()
end

local function wait_idle(s, turns)
  t.wait_for(function()
    local st = s.state
    return #st.turns >= (turns or 1)
      and st.turns[#st.turns].status ~= "running"
      and st.session.status == "idle"
  end, "the turn to end")
end

local function view_of(s)
  local view = session_ui.views[s.id]
  t.wait_for(function()
    return not view.scheduled
  end, "the redraw")
  return view
end

local function buffer_text(s)
  return table.concat(view_of(s):lines(), "\n")
end

t.test("e2e: new session, prompt, stream, approve with a key", function()
  start("permission_allowed")
  local s = new_session()
  t.ok(panel.is_open(), "the panel opens")
  t.eq(api.nvim_win_get_buf(panel.session_win), session_ui.views[s.id].buf)
  t.eq(#calls_to("project/list"), 1)
  t.eq(#calls_to("project/add"), 0)
  t.eq(calls_to("session/create")[1].params.agent_id, "mock")

  ac.ask("script: permission\nClean the build directory")
  t.wait_for(function()
    return #s.state:open_requests() == 1
  end, "the permission request")
  local view = view_of(s)
  t.contains(buffer_text(s), "⚑ Permission: Run `rm -rf build`")
  t.contains(buffer_text(s), "[a] Allow once  [A] Always allow  [d] Deny")

  api.nvim_set_current_win(panel.session_win)
  t.ok(vim.fn.maparg("a", "n") ~= "", "a is bound")
  t.ok(vim.fn.maparg("A", "n") ~= "", "A is bound")
  t.ok(vim.fn.maparg("d", "n") ~= "", "d is bound")
  t.eq(vim.fn.maparg("s", "n"), "", "s is not offered, so not bound")
  t.eq(vim.fn.maparg("D", "n"), "", "D is not offered, so not bound")

  api.nvim_feedkeys("a", "x", false)
  wait_idle(s)
  local respond = calls_to("request/respond")
  t.eq(#respond, 1)
  t.eq(respond[1].params.resolution, { type = "option", option_id = "allow" })
  t.eq(s.state:view(), (t.final_view("permission_allowed")))
  view = view_of(s)
  t.contains(buffer_text(s), "⚑ Run `rm -rf build` — Allow once by agentcode.nvim")
  t.contains(buffer_text(s), "Done: removed `build/`.")
  api.nvim_set_current_win(panel.session_win)
  t.eq(vim.fn.maparg("a", "n"), "", "unbound once answered")
  t.ok(view.flushes > 0)
  t.eq(ac.statusline({ format = "plain" }), "mock · mock-small · idle · <1% · $0.0012")
  t.eq(ac.statusline(), "mock · mock-small · idle · <1％ · $0.0012")
  t.eq(ac.statusline({ format = "escaped" }), "mock · mock-small · idle · <1%% · $0.0012")
  t.eq(#t.notified("bridge stopped"), 0)
end)

t.test("e2e: a request while the panel is hidden notifies; deny with :AgentCode respond", function()
  start("permission_denied")
  local s = new_session()
  vim.cmd("AgentCode")
  t.ok(not panel.is_open(), ":AgentCode toggles the panel off")
  s:send("script: permission\nClean the build directory")
  t.wait_for(function()
    return #t.notified("asks permission") == 1
  end, "the notification")
  t.ok(ac.statusline():find("waiting", 1, true) ~= nil, "the statusline shows the wait")

  vim.ui.select = function(items, _, on_choice)
    for _, item in ipairs(items) do
      if item.label == "Deny" then
        return on_choice(item)
      end
    end
    on_choice(nil)
  end
  vim.cmd("AgentCode respond")
  wait_idle(s)
  t.eq(calls_to("request/respond")[1].params.resolution, { type = "option", option_id = "deny" })
  t.eq(s.state:view(), (t.final_view("permission_denied")))
end)

t.test("e2e: a question answered from the session buffer", function()
  start("question")
  local s = new_session()
  ac.ask("script: question\nSet up the release")
  t.wait_for(function()
    return #s.state:open_requests() == 1
  end, "the question")
  view_of(s)
  t.contains(buffer_text(s), "Branch: Which branch should I use?")
  local prompts = {}
  vim.ui.select = function(items, opts, on_choice)
    prompts[#prompts + 1] = opts.prompt
    for _, item in ipairs(items) do
      if item.label == "dev" then
        return on_choice(item)
      end
    end
    on_choice(nil)
  end
  vim.ui.input = function(opts, on_confirm)
    prompts[#prompts + 1] = opts.prompt
    on_confirm("Run the tests first")
  end
  api.nvim_set_current_win(panel.session_win)
  api.nvim_feedkeys("r", "x", false)
  wait_idle(s)
  t.eq(#prompts, 2)
  t.eq(calls_to("request/respond")[1].params.resolution, {
    type = "answers",
    answers = {
      branch = { option_ids = { "dev" } },
      note = { option_ids = {}, text = "Run the tests first" },
    },
  })
  t.eq(s.state:view(), (t.final_view("question")))
  t.contains(buffer_text(s), "→ dev")
end)

t.test("e2e: a question can be declined", function()
  start("question")
  local s = new_session()
  ac.ask("script: question\nSet up the release")
  t.wait_for(function()
    return #s.state:open_requests() == 1
  end, "the question")
  -- The recorded answer is `answers`; the replayer checks methods only, so
  -- a declined answer gets the recorded reply and the transcript plays on.
  api.nvim_set_current_win(panel.session_win)
  view_of(s)
  api.nvim_feedkeys("x", "x", false)
  wait_idle(s)
  t.eq(calls_to("request/respond")[1].params.resolution, { type = "declined" })
end)

t.test("e2e: :AgentCode stop interrupts the running turn", function()
  start("interrupted_turn")
  local s = new_session()
  ac.ask("script: interrupt\nWait for a long time")
  t.wait_for(function()
    local item = s.state:item("itm_0002")
    return item and item.status == "in_progress"
  end, "the running command")
  vim.cmd("AgentCode stop")
  wait_idle(s)
  t.eq(#calls_to("turn/interrupt"), 1)
  t.eq(s.state.turns[1].status, "interrupted")
  t.eq(s.state:view(), (t.final_view("interrupted_turn")))
  t.contains(buffer_text(s), "## Turn 1 · interrupted")
end)

t.test("e2e: the prompt buffer sends with Enter, clears, and keeps history", function()
  start("plain_reply")
  local s = new_session()
  t.eq(api.nvim_get_current_win(), panel.prompt_win, "the prompt has focus")
  api.nvim_buf_set_lines(prompt.buf, 0, -1, false, { "script: plain", "Hello there" })
  vim.cmd("stopinsert")
  api.nvim_feedkeys(api.nvim_replace_termcodes("<CR>", true, false, true), "x", false)
  t.eq(api.nvim_buf_get_lines(prompt.buf, 0, -1, false), { "" }, "cleared on send")
  wait_idle(s)
  local start_calls = calls_to("turn/start")
  t.eq(#start_calls, 1)
  t.eq(start_calls[1].params.input, { { type = "text", text = "script: plain\nHello there" } })
  t.eq(s.state:view(), (t.final_view("plain_reply")))
  api.nvim_feedkeys(api.nvim_replace_termcodes("<C-p>", true, false, true), "x", false)
  t.eq(
    api.nvim_buf_get_lines(prompt.buf, 0, -1, false),
    { "script: plain", "Hello there" },
    "history"
  )
  api.nvim_feedkeys(api.nvim_replace_termcodes("<C-n>", true, false, true), "x", false)
  t.eq(api.nvim_buf_get_lines(prompt.buf, 0, -1, false), { "" }, "back to the draft")
end)

t.test("e2e: Ctrl-S sends from insert mode", function()
  start("reasoning_reply")
  local s = new_session()
  api.nvim_set_current_win(panel.prompt_win)
  api.nvim_feedkeys(
    api.nvim_replace_termcodes("iscript: reasoning<CR>Think first<C-s>", true, false, true),
    "x",
    false
  )
  wait_idle(s)
  t.eq(
    calls_to("turn/start")[1].params.input,
    { { type = "text", text = "script: reasoning\nThink first" } }
  )
  t.eq(s.state:view(), (t.final_view("reasoning_reply")))
end)

t.test("e2e: a range sent with ask becomes a selection block", function()
  local dir = start("plain_reply")
  local file = dir .. "/notes.txt"
  vim.fn.writefile({ "one", "two", "three", "four" }, file)
  vim.cmd.edit(file)
  local s = new_session()
  api.nvim_set_current_win(vim.fn.bufwinid(vim.fn.bufnr(file)))
  vim.cmd("2,3AgentCode ask script: plain")
  wait_idle(s)
  local input = calls_to("turn/start")[1].params.input
  t.eq(input, {
    {
      type = "selection",
      -- Relative to the project root: the fixture session's workspace is
      -- elsewhere, and a relative path names the file in any workspace.
      path = "notes.txt",
      range = { start_line = 2, end_line = 3 },
      text = "two\nthree",
    },
    { type = "text", text = "script: plain" },
  })
end)

t.test("e2e: ask --diagnostics --quickfix attaches both", function()
  local dir = start("plain_reply")
  local file = dir .. "/bad.lua"
  vim.fn.writefile({ "local x =", "return y" }, file)
  vim.cmd.edit(file)
  local buf = api.nvim_get_current_buf()
  local ns = api.nvim_create_namespace("agentcode.test.ask")
  vim.diagnostic.set(ns, buf, {
    { lnum = 1, col = 0, severity = vim.diagnostic.severity.ERROR, message = "undefined y" },
  })
  vim.fn.setqflist(
    {},
    " ",
    { title = "lint", items = { { filename = file, lnum = 1, text = "syntax" } } }
  )
  local s = new_session()
  api.nvim_set_current_win(vim.fn.bufwinid(buf))
  vim.cmd("AgentCode ask --diagnostics --quickfix script: plain")
  wait_idle(s)
  t.eq(calls_to("turn/start")[1].params.input, {
    {
      type = "diagnostics",
      path = "bad.lua",
      entries = { { line = 2, severity = "error", message = "undefined y" } },
    },
    { type = "file", path = "bad.lua", range = { start_line = 1, end_line = 1 } },
    { type = "text", text = "Quickfix list (lint):\nbad.lua:1: syntax" },
    { type = "text", text = "script: plain" },
  })
  vim.diagnostic.reset(ns, buf)
  vim.fn.setqflist({}, "f")
end)

t.test("e2e: a range without text is attached to the prompt", function()
  local dir = start("plain_reply")
  local file = dir .. "/code.lua"
  vim.fn.writefile({ "local x = 1", "return x" }, file)
  vim.cmd.edit(file)
  local s = new_session()
  api.nvim_set_current_win(vim.fn.bufwinid(vim.fn.bufnr(file)))
  vim.cmd("1AgentCode ask")
  t.eq(api.nvim_get_current_win(), panel.prompt_win)
  t.contains(prompt.winbar(), "+code.lua:1-1")
  api.nvim_buf_set_lines(prompt.buf, 0, -1, false, { "what is x?" })
  prompt.send()
  wait_idle(s)
  local input = calls_to("turn/start")[1].params.input
  t.eq(#input, 2)
  t.eq(input[1].type, "selection")
  t.eq(input[1].text, "local x = 1")
  t.eq(input[2], { type = "text", text = "what is x?" })
  t.eq(#prompt.attachments, 0)
end)

t.test("e2e: an unknown project is added before the session is created", function()
  local dir = start("plain_reply", { add = true })
  new_session()
  t.eq(#calls_to("project/add"), 1)
  t.eq(calls_to("project/add")[1].params.root, projects.normalize(dir))
  t.eq(calls_to("session/create")[1].params.project_id, "prj_0001")
end)

t.test("e2e: :AgentCode connect restarts the bridge with a server", function()
  t.capture_notify()
  local out = vim.fn.tempname()
  ac.setup({ bridge = { cmd = { "sh", "-c", 'echo "$@" > "$0"; exec sleep 30', out } } })
  vim.cmd("AgentCode connect work")
  t.wait_for(function()
    return vim.fn.filereadable(out) == 1 and #vim.fn.readfile(out) > 0
  end, "the bridge to start")
  t.eq(vim.fn.readfile(out), { "--server work" })
  t.eq(config.get().server, "work")
end)

t.test("e2e: controls follow capabilities, not agent names", function()
  t.capture_notify()
  ac.setup({ flush_ms = 10 })
  local sent = {}
  client.call = function(method, params, cb)
    sent[#sent + 1] = method
    vim.schedule(function()
      cb(nil, { turn_id = "trn_1" })
    end)
  end
  local function running_session(steer)
    local s = session_mod.new("ses_caps_" .. tostring(steer))
    s.state:apply_subscribe({
      mode = "snapshot",
      session = {
        id = s.id,
        agent_id = "same-agent",
        status = "running",
        usage = {},
        capabilities = { steer = steer },
      },
      turns = { { id = "trn_1", index = 0, status = "running", usage = {} } },
      items = {},
      in_flight = {},
      requests = {},
      last_seq = 1,
      has_older = false,
    })
    return s
  end
  local steerable = running_session(true)
  local plain = running_session(false)
  local results = {}
  steerable:send("more", function(err)
    results.steer = err
  end)
  plain:send("more", function(err)
    results.plain = err
  end)
  t.wait_for(function()
    return #sent == 1 and results.plain ~= nil
  end)
  t.eq(sent, { "turn/steer" })
  t.eq(results.plain.code, -32004)
  local render = require("agentcode.ui.render")
  t.contains(render.hints(steerable.state), "prompt adds to the running turn")
  t.eq(render.hints(plain.state):find("adds to the running turn", 1, true), nil)
end)

t.test("e2e: a file outside the workspace and the project keeps its absolute path", function()
  start("plain_reply")
  local s = new_session()
  local other = vim.fn.tempname() .. "-outside.txt"
  vim.fn.writefile({ "x" }, other)
  vim.cmd.edit(other)
  vim.cmd("1AgentCode ask script: plain")
  wait_idle(s)
  t.eq(calls_to("turn/start")[1].params.input[1].path, projects.normalize(other))
end)

t.test("e2e: agents not probed yet can be picked; missing ones cannot", function()
  t.capture_notify()
  ac.setup({})
  client.call = function(method, _, cb)
    vim.schedule(function()
      cb(nil, {
        agents = {
          { id = "fresh", name = "Fresh", availability = "unknown" },
          { id = "gone", name = "Gone", availability = "not_installed" },
          { id = "out", name = "Out", availability = "unauthenticated" },
        },
      })
    end)
    t.eq(method, "agent/list")
  end
  local picked
  require("agentcode.sessions").pick_agent(function(id)
    picked = id
  end)
  t.wait_for(function()
    return picked ~= nil
  end, "the only selectable agent")
  t.eq(picked, "fresh")
end)

t.test("e2e: a session opened from a script gets its view and notifications", function()
  start("permission_denied")
  local opened
  ac.sessions.create({}, function(err, s)
    opened = err or s
  end)
  t.wait_for(function()
    return opened ~= nil
  end, "the session")
  t.ok(not panel.is_open(), "scripts do not open the panel")
  t.ok(session_ui.views[opened.id] ~= nil, "the view exists")
  opened:send("script: permission\nClean the build directory")
  t.wait_for(function()
    return #t.notified("asks permission") == 1
  end, "the notification")
end)
