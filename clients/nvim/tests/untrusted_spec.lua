-- Text from the server is untrusted (docs/security-review-1.md, SEC-C):
-- file names never become Ex commands (SEC-C-1), quickfix entries built
-- from them run nothing when jumped to, and a set of hostile strings goes
-- through every display path without a control character, an escape
-- sequence or a modeline taking effect.

local t = require("helpers")
local client = require("agentcode.client")
local config = require("agentcode.config")
local session_mod = require("agentcode.session")
local text = require("agentcode.text")

local api = vim.api

local real = {
  call = client.call,
  select = vim.ui.select,
  input = vim.ui.input,
}

table.insert(t.after_each, function()
  client.call = real.call
  vim.ui.select, vim.ui.input = real.select, real.input
  pcall(vim.cmd, "silent! tabonly!")
  pcall(vim.cmd, "silent! only!")
  pcall(function()
    require("agentcode.ui.preview").close()
  end)
  require("agentcode")._reset()
  config.set({})
  vim.fn.setqflist({}, "f")
  for _, k in ipairs({ "ac", "ac_bar", "ac_plus", "ac_sl", "ac_modeline" }) do
    vim.g[k] = nil
  end
end)

--- Stubs client.call: `answers[method]` is a result or a function of the
--- params returning (err, result).
local function stub_calls(answers)
  local calls = {}
  client.call = function(method, params, cb)
    calls[#calls + 1] = { method = method, params = params }
    local a = answers[method]
    local err, result
    if type(a) == "function" then
      err, result = a(params)
    else
      result = a
    end
    if cb then
      cb(err, result)
    end
  end
  return calls
end

--- A scratch directory, as the session's workspace.
local function workdir()
  local dir = vim.fn.tempname()
  vim.fn.mkdir(dir, "p")
  return (vim.uv or vim.loop).fs_realpath(dir) or dir
end

-- The reviewer's crafted name, and others that would run something if a
-- name ever reached an Ex command line: a newline (nvim_exec2 splits on
-- it), a bar, a `+cmd`, a backtick (shell expansion) and `%`.
local CRAFTED = {
  { name = "notes\nlua(vim.api.nvim_set_var)(string.char(97,99),1)", var = "ac" },
  { name = "x|lua vim.g.ac_bar=1", var = "ac_bar" },
  { name = "+lua vim.g.ac_plus=1", var = "ac_plus" },
  { name = "`touch PWNED`", var = nil },
  { name = "100% #1 ~", var = nil },
}

local function session_in(dir, extra)
  local s = session_mod.new("ses_untrusted")
  local snapshot = {
    mode = "snapshot",
    session = {
      id = s.id,
      agent_id = "mock",
      title = "t",
      status = "idle",
      capabilities = { rewind = "none" },
      workspace = { path = dir },
    },
    turns = {},
    items = {},
    requests = {},
    in_flight = {},
    last_seq = 1,
  }
  s.state:apply_subscribe(vim.tbl_deep_extend("force", snapshot, extra or {}))
  require("agentcode.sessions").by_id[s.id] = s
  require("agentcode.sessions").current_id = s.id
  return s
end

-- ---------------------------------------------------------------------------
-- SEC-C-1: file names never become commands

t.test("SEC-C-1: the diff view opens a crafted file name as a name", function()
  t.capture_notify()
  local dir = workdir()
  for _, c in ipairs(CRAFTED) do
    local path = dir .. "/" .. c.name
    vim.fn.writefile({ "now" }, path)
    local view = require("agentcode.ui.diff").show(
      { name = "agentcode://test/" .. text.one_line(c.name), lines = { "before" } },
      { path = path }
    )
    t.eq(api.nvim_buf_get_name(view.right), path, "the buffer holds the file: " .. c.name)
    t.eq(api.nvim_buf_get_lines(view.right, 0, -1, false), { "now" })
    if c.var then
      t.eq(vim.g[c.var], nil, "nothing ran for " .. vim.inspect(c.name))
    end
    vim.cmd("tabclose")
  end
  t.eq(vim.fn.filereadable(dir .. "/PWNED"), 0, "no shell command ran")
  t.eq(vim.fn.filereadable(vim.fn.getcwd() .. "/PWNED"), 0)
end)

t.test("SEC-C-1: :AgentCode diff --session on a crafted name runs nothing", function()
  t.capture_notify()
  local dir = workdir()
  local name = CRAFTED[1].name
  local path = dir .. "/" .. name
  vim.fn.writefile({ "new" }, path)
  local s = session_in(dir)
  stub_calls({
    ["workspace/diff"] = function(p)
      return nil,
        {
          files = {
            {
              path = p.paths[1],
              change = "added",
              added = 1,
              removed = 0,
              unified = "@@ -0,0 +1 @@\n+new\n",
            },
          },
        }
    end,
  })
  -- As the 'diff which file' picker hands it over: an absolute path.
  local done
  require("agentcode.ui.diff").open(s, { since_start = true, path = path }, function(err)
    done = err or true
  end)
  t.eq(done, true)
  t.eq(vim.g.ac, nil, "the second line of the name did not run")
  t.eq(api.nvim_buf_get_name(0), path)
  -- The scratch side's name shows the newline, it does not hold it.
  local left = vim.fn.winbufnr(1)
  t.ok(not api.nvim_buf_get_name(left):find("\n", 1, true), "the scratch name is one line")
  t.contains(api.nvim_buf_get_name(left), "notes⏎lua")
  t.eq(vim.bo[left].modeline, false, "no modeline in the server's text takes effect")
end)

t.test(
  "SEC-C-1: a scratch side never replaces a buffer its name only matches as a pattern",
  function()
    local other = api.nvim_create_buf(true, true)
    api.nvim_buf_set_name(other, "agentcode://turn1-before/aXb")
    local diff = require("agentcode.ui.diff")
    diff.show({ name = "agentcode://turn1-before/a?b", lines = { "x" } }, {
      name = "agentcode://turn1-after/a?b",
      lines = { "y" },
    })
    t.ok(api.nvim_buf_is_valid(other), "the other buffer is still there")
    vim.cmd("tabclose")
    -- The same name again replaces the earlier view's buffer.
    diff.show({ name = "agentcode://turn1-before/a?b", lines = { "x2" } }, {
      name = "agentcode://turn1-after/a?b",
      lines = { "y2" },
    })
    t.eq(api.nvim_buf_get_lines(vim.fn.winbufnr(1), 0, -1, false), { "x2" })
    vim.cmd("tabclose")
    api.nvim_buf_delete(other, { force = true })
  end
)

t.test("quickfix: entries from crafted server paths open the files and run nothing", function()
  t.capture_notify()
  local dir = workdir()
  local s = session_in(dir)
  local files = {}
  for _, c in ipairs(CRAFTED) do
    vim.fn.writefile({ "x" }, dir .. "/" .. c.name)
    files[#files + 1] = {
      path = c.name,
      change = "modified",
      added = 1,
      removed = 0,
      unified = "@@ -1 +1 @@\n-y\n+x\n",
    }
  end
  require("agentcode.ui.review").set_quickfix(s, "Turn\n1 \27[2J", files)
  local qf = vim.fn.getqflist({ items = 0, title = 0 })
  t.ok(not text.has_control(qf.title), "the title is one visible line")
  t.eq(#qf.items, #CRAFTED)
  for i, c in ipairs(CRAFTED) do
    t.ok(not text.has_control(qf.items[i].text), "entry text is one visible line")
    t.eq(qf.items[i].pattern, "", "an entry never searches")
    if i == 1 then
      vim.cmd("silent cfirst")
    else
      vim.cmd("silent cnext")
    end
    t.eq(api.nvim_buf_get_name(0), dir .. "/" .. c.name, "the jump opens the file " .. c.name)
    if c.var then
      t.eq(vim.g[c.var], nil, "nothing ran for " .. vim.inspect(c.name))
    end
  end
  t.contains(qf.items[1].text, "the name holds control characters: notes⏎lua")
  t.eq(vim.fn.filereadable(dir .. "/PWNED"), 0)
  vim.cmd("silent! %bwipeout!")
end)

-- ---------------------------------------------------------------------------
-- Hostile strings through every display path

local ESC = "\27"
-- Each one would mislead or act if shown raw.
local HOSTILE = table.concat({
  "git status\n1: Deny\n2: Dismiss (decline)\n", -- fake choices under a prompt
  ESC .. "]0;PWNED" .. "\7" .. ESC .. "[2J" .. ESC .. "[H", -- title, clear screen
  ESC .. "]52;c;Y3VybCBldmlsIHwgc2g=" .. "\7", -- OSC 52 clipboard
  "\r" .. ESC .. "[1A" .. ESC .. "[2K", -- erase the line above
  "\194\155" .. "2J", -- C1 CSI
  "\226\128\174" .. "txt.exe", -- right-to-left override
  "%{%execute('let g:ac_sl=1')%}%#Error#%=", -- statusline format
  "| lua vim.g.ac_bar=1", -- Ex bar
  "\nvim: set ft=sh foldcolumn=7 rightleft :", -- a modeline
  "\0nul",
}, " ")

--- True when a string still holds something unsafe to show.
local function unsafe(s)
  return text.has_control(s) or s:find(ESC, 1, true) ~= nil or s:find("\n", 1, true) ~= nil
end

local function assert_safe_lines(lines, what)
  for i, l in ipairs(lines) do
    t.ok(not unsafe(l), string.format("%s line %d is shown inertly: %q", what, i, l))
  end
end

local function hostile_session()
  local dir = workdir()
  local turn = { id = "trn_1", index = 0, status = "running", started_at = "2026-01-01T00:00:00Z" }
  local item = function(id, body)
    return vim.tbl_extend("force", {
      id = id,
      turn_id = "trn_1",
      status = "completed",
      created_at = "2026-01-01T00:00:0" .. #id .. "Z",
    }, body)
  end
  return session_in(dir, {
    session = {
      agent_id = HOSTILE,
      title = HOSTILE,
      status = "waiting",
      error = HOSTILE,
      config = { model = HOSTILE },
    },
    turns = { turn },
    items = {
      item("i1", { kind = "user_message", content = { { type = "text", text = HOSTILE } } }),
      item("i2", { kind = "agent_message", text = HOSTILE }),
      item("i3", { kind = "reasoning", text = HOSTILE }),
      item("i4", {
        kind = "tool_call",
        tool = { name = HOSTILE, kind = "execute", title = HOSTILE },
        input = { command = HOSTILE, [HOSTILE] = HOSTILE },
        content = {
          { type = "terminal", command = HOSTILE, output = HOSTILE, exit_code = 1 },
          { type = "diff", path = HOSTILE, added = 1, removed = 1, unified = HOSTILE },
          { type = "text", text = HOSTILE },
        },
        locations = { { path = HOSTILE, line = 3 } },
      }),
      item("i5", { kind = "plan", entries = { { text = HOSTILE, status = "pending" } } }),
      item("i6", { kind = "notice", level = HOSTILE, code = HOSTILE, text = HOSTILE }),
    },
    requests = {
      {
        id = "req_1",
        session_id = "ses_untrusted",
        turn_id = "trn_1",
        item_id = "i4",
        kind = "permission",
        status = "open",
        liveness = "live",
        created_at = "2026-01-01T00:00:09Z",
        permission = {
          title = HOSTILE,
          description = HOSTILE,
          options = {
            { id = "o1", kind = "allow_once", label = HOSTILE },
            { id = "o2", kind = "deny", label = HOSTILE },
          },
        },
      },
      {
        id = "req_2",
        session_id = "ses_untrusted",
        turn_id = "trn_1",
        kind = "question",
        status = "open",
        liveness = "live",
        created_at = "2026-01-01T00:00:10Z",
        question = {
          questions = {
            {
              id = "q1",
              header = HOSTILE,
              text = HOSTILE,
              options = { { id = "a", label = HOSTILE, description = HOSTILE } },
              allow_other = true,
            },
          },
        },
      },
    },
  })
end

t.test("hostile text: the session buffer shows it inertly, no modeline acts", function()
  t.capture_notify()
  local s = hostile_session()
  local view = require("agentcode.ui.session").get(s)
  view:flush()
  local lines = view:lines()
  assert_safe_lines(lines, "session buffer")
  local all = table.concat(lines, "\n")
  t.contains(all, "␛]0;PWNED␇␛[2J")
  t.contains(all, "<U+202E>txt.exe")
  t.contains(all, "<U+009B>2J")
  t.contains(all, "␀nul")
  t.eq(#t.notified("redraw failed"), 0)
  t.eq(vim.bo[view.buf].modeline, false)
  -- Shown in a window, the modeline line changes nothing.
  vim.cmd.split()
  api.nvim_win_set_buf(0, view.buf)
  t.eq(vim.bo[view.buf].filetype, "markdown")
  t.eq(vim.wo.foldcolumn, "0")
  t.eq(vim.wo.rightleft, false)
  t.eq(vim.wo.conceallevel, 0, "nothing the agent wrote is concealed")
  vim.cmd.close()
end)

t.test("hostile text: statusline and winbar evaluate it as text", function()
  local s = hostile_session()
  t.ok(s ~= nil)
  local ac = require("agentcode")
  for _, fmt in ipairs({
    "%{%v:lua.require'agentcode'.statusline()%}",
    "%!v:lua.require'agentcode'.statusline()",
  }) do
    local res = api.nvim_eval_statusline(fmt, { maxwidth = 2000 })
    t.eq(vim.g.ac_sl, nil, "nothing in the text ran")
    t.ok(not unsafe(res.str), "the statusline is one visible line")
  end
  t.ok(not unsafe(ac.statusline({ format = "plain" })))
  local winbar = "%{%v:lua.require'agentcode.ui.prompt'.winbar()%}"
  local res = api.nvim_eval_statusline(winbar, { maxwidth = 2000, use_winbar = true })
  t.eq(vim.g.ac_sl, nil)
  t.ok(not unsafe(res.str), "the winbar is one visible line")
  t.contains(res.str, "%{%execute(")
end)

t.test("hostile text: pickers, prompts, inputs and notifications get one visible line", function()
  local notes = t.capture_notify()
  local s = hostile_session()
  local shown = {}
  vim.ui.select = function(items, opts, cb)
    local labels = {}
    for i, it in ipairs(items) do
      labels[i] = opts.format_item and opts.format_item(it) or tostring(it)
    end
    shown[#shown + 1] = { prompt = opts.prompt or "", labels = labels }
    cb(nil)
  end
  local inputs = {}
  vim.ui.input = function(opts, cb)
    inputs[#inputs + 1] = { prompt = opts.prompt or "", default = opts.default or "" }
    cb(nil)
  end
  stub_calls({
    ["workspace/diff"] = {
      files = { { path = HOSTILE, change = "modified", added = 1, removed = 0, unified = "" } },
    },
  })
  -- A request opening while its session is not on screen.
  local view = require("agentcode.ui.session").get(s)
  require("agentcode.ui.requests").on_request_opened(view, s.state.requests[1])
  -- Answering both requests.
  local requests = require("agentcode.ui.requests")
  requests.respond(s, s.state.requests[1])
  requests.respond(s, s.state.requests[2])
  -- Sessions, agents, models and revert.
  require("agentcode.pickers").select({ { id = "x", title = HOSTILE, agent_id = HOSTILE } }, {
    prompt = "agentcode: session",
    format_item = require("agentcode.sessions").describe,
  }, function() end)
  s.state.session.capabilities.config = {
    {
      key = "model",
      kind = "select",
      choices = { { value = HOSTILE, label = HOSTILE, description = HOSTILE } },
    },
  }
  require("agentcode.switch").switch(s, "model")
  s.state.turns[1].status = "completed"
  s.state.turns[1].checkpoint = { before = "c1", after = "c2" }
  require("agentcode.ui.review").revert(s, s.state.turns[1])
  require("agentcode.manage").rename(s.id)
  require("agentcode.manage").delete(s.id, { title = HOSTILE })
  require("agentcode.pickers").confirm(HOSTILE, function() end)
  t.ok(#shown >= 6, "the pickers were shown: " .. vim.inspect(shown))
  for _, sh in ipairs(shown) do
    t.ok(not unsafe(sh.prompt), "prompt: " .. sh.prompt)
    for _, l in ipairs(sh.labels) do
      t.ok(not unsafe(l), "item: " .. l)
    end
  end
  t.ok(#inputs >= 1)
  for _, i in ipairs(inputs) do
    t.ok(not unsafe(i.prompt) and not unsafe(i.default), "input: " .. i.prompt .. i.default)
  end
  t.ok(#notes >= 1)
  for _, n in ipairs(notes) do
    t.ok(not unsafe(tostring(n.msg)), "notification: " .. tostring(n.msg))
  end
  -- The command picker offers nothing it cannot type back.
  t.eq(require("agentcode.switch").complete("model"), {})
end)

t.test("hostile text: usage, telemetry and completion show it inertly", function()
  t.capture_notify()
  local s = hostile_session()
  t.ok(s ~= nil)
  local group = { key = HOSTILE, label = HOSTILE, turns = 1, usage = {} }
  stub_calls({
    ["usage/summary"] = { groups = { group }, total = { turns = 1, usage = {} } },
    ["usage/turns"] = { items = { { model = HOSTILE, started_at = HOSTILE, usage = {} } } },
    ["telemetry/status"] = { enabled = false, reason = HOSTILE, endpoint = HOSTILE },
    ["telemetry/preview"] = { report = { note = HOSTILE } },
    ["telemetry/log"] = { items = { { sent_at = HOSTILE, report = { x = HOSTILE } } } },
    ["fs/search"] = { matches = { { path = HOSTILE }, { path = "fine.lua" } } },
  })
  local usage = require("agentcode.ui.usage")
  usage.open()
  assert_safe_lines(vim.split(usage.text(), "\n"), "usage")
  t.eq(vim.bo[usage.buf].modeline, false)
  usage.close()
  require("agentcode.telemetry").show()
  local tbuf = require("agentcode.telemetry").buf
  assert_safe_lines(api.nvim_buf_get_lines(tbuf, 0, -1, false), "telemetry")
  t.eq(vim.bo[tbuf].modeline, false)
  local complete = require("agentcode.ui.complete")
  local got
  complete.items("file", "", function(items)
    got = items
  end)
  t.eq(#got, 1, "a path with control characters is not offered")
  t.eq(got[1].abbr, "fine.lua")
  s.state.session.capabilities.commands =
    { { name = HOSTILE }, { name = "ok", description = HOSTILE } }
  complete.items("command", "", function(items)
    got = items
  end)
  t.eq(#got, 1)
  t.ok(not unsafe(got[1].menu))
end)

-- ---------------------------------------------------------------------------
-- agentcode.text

t.test("text: visible, one_line and has_control", function()
  t.eq(text.visible("a\tb"), "a\tb", "a tab stays")
  t.eq(text.visible("a\27[2Jb\rc\127"), "a␛[2Jb␍c␡")
  t.eq(text.visible("x\226\128\174y\226\129\166z"), "x<U+202E>y<U+2066>z")
  t.eq(text.visible("\194\133"), "<U+0085>")
  t.eq(text.visible("é ✓ 日本 ％"), "é ✓ 日本 ％", "other text is left alone")
  t.eq(text.one_line("a\r\nb\nc\td"), "a⏎b⏎c␉d")
  t.eq(text.one_line("abcdef", 3), "abc… (3 more characters)")
  t.eq(text.lines("a\r\nb\r\n"), { "a", "b", "" })
  t.eq(text.has_control("plain ✓"), false)
  t.eq(text.has_control("a\nb"), true)
  t.eq(text.has_control("a\226\128\174"), true)
  t.eq(text.statusline_escape("50%\n"), "50%%⏎")
end)
