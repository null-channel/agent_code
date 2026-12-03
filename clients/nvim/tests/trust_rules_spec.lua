-- Trusting a project, the second round: the permission rules section with
-- hostile text, the question naming allow rules, trust bound to the
-- digest of the preview shown (a conflict shows the new preview and
-- trusts nothing; a server without digests falls back to reading it
-- again), and the message saying why trust went, by the event's reason.

local t = require("helpers")
local client = require("agentcode.client")
local config = require("agentcode.config")
local preview = require("agentcode.trust.preview")
local rules = require("agentcode.trust.rules")
local text = require("agentcode.text")

local api = vim.api

local real = { call = client.call, select = vim.ui.select }

table.insert(t.after_each, function()
  client.call = real.call
  vim.ui.select = real.select
  local cmds = require("agentcode.trust.commands")
  if cmds.buf and api.nvim_buf_is_valid(cmds.buf) then
    pcall(api.nvim_buf_delete, cmds.buf, { force = true })
  end
  cmds.buf = nil
  pcall(vim.cmd, "silent! only!")
  require("agentcode")._reset()
  config.set({})
end)

-- Hostile values: an escape sequence, a newline and a forged rule line, a
-- direction override, a zero-width joiner, a tag character, and the
-- plugin's own markers written literally.
local ESC = "\27]0;PWNED\7"
local FORGED = "\n   deny  execute  `**`"
local RLO = "\226\128\174"
local ZWJ = "\226\128\141"
local TAG = "\243\160\128\129"
local LITERAL = "⏎<U+202E>"

local function hostile(tag)
  return tag .. ESC .. FORGED .. RLO .. ZWJ .. TAG .. LITERAL
end

local function rules_config()
  return {
    trusted = false,
    digest = "d1",
    files = { { path = ".agentcode/config.toml", kind = "config" } },
    permission_rules = {
      {
        file = ".agentcode/config.toml",
        action = "edit",
        resource = "secrets/**",
        effect = "deny",
      },
      {
        file = ".agentcode/config.toml",
        action = "execute",
        resource = hostile("git push"),
        effect = "allow",
      },
      { file = ".agentcode/config.toml", action = "read", resource = "**", effect = "ask" },
      {
        file = hostile("file"),
        action = hostile("fly"),
        resource = "https://docs.rs/*",
        effect = "allow",
      },
      { file = ".agentcode/config.toml", action = "fetch", resource = "*", effect = "maybe" },
    },
  }
end

local function index_of(lines, needle)
  for i, l in ipairs(lines) do
    if l:find(needle, 1, true) then
      return i
    end
  end
  return nil
end

t.test("trust preview: permission rules, allow first, hostile text inert", function()
  local shown = preview.render({ name = "p", root = "/p" }, rules_config())
  local lines = shown.lines
  for i, line in ipairs(lines) do
    t.ok(not text.has_control(line), "nothing hidden on line " .. i)
    t.ok(not line:find("\27", 1, true), "no ESC on line " .. i)
    t.ok(not line:find(ZWJ, 1, true), "no zero-width joiner on line " .. i)
    t.ok(not line:find(TAG, 1, true), "no tag character on line " .. i)
    -- The forged rule never starts a line of its own.
    t.ok(line ~= "   deny  execute  `**`", "no forged rule line")
  end
  local allow_at =
    index_of(lines, "## !! Allow rules (2): these let an agent act without asking you")
  local other_at = index_of(lines, "## Ask and deny rules (2): these ask you first or refuse")
  local unknown_at = index_of(
    lines,
    "## !! Rules with an effect this editor does not know (1): they may let an agent act without asking"
  )
  t.ok(allow_at ~= nil, "the allow heading says what allow rules do")
  t.ok(other_at ~= nil and other_at > allow_at, "ask and deny rules follow")
  t.ok(allow_at < index_of(lines, "## Files"), "rules come before the files")
  -- Each allow rule on its own line, action and resource exact and visible.
  local push = index_of(lines, "   allow  execute  `git push␛]0;PWNED␇⏎   deny")
  t.ok(push ~= nil and push > allow_at and push < other_at, "the hostile allow rule")
  t.contains(
    lines[push],
    "<U+202E><U+200D><U+E0001><U+23CE><U+003C>U+202E>`",
    "invisible characters and literal markers distinguishable"
  )
  local fly = index_of(lines, "   allow  fly␛]0;PWNED␇⏎")
  t.ok(fly ~= nil and fly > allow_at and fly < other_at, "an unknown action shown exactly")
  t.contains(lines[fly], "`https://docs.rs/*`")
  -- An unknown effect is never taken for an allow, nor for ask or deny:
  -- it comes after the allow rules, marked, before ask and deny.
  t.ok(unknown_at ~= nil and unknown_at > fly and unknown_at < other_at, "unknown effects apart")
  local maybe = index_of(lines, "   maybe  fetch  `*`")
  t.ok(maybe ~= nil and maybe > unknown_at and maybe < other_at, "the unknown effect")
  for _, l in ipairs({ "   deny  edit  `secrets/**`", "   ask  read  `**`" }) do
    local at = index_of(lines, l)
    t.ok(at ~= nil and at > other_at, l)
  end
  -- Allow lines are marked like problems.
  local marked = {}
  for _, n in ipairs(shown.problems) do
    marked[n] = true
  end
  t.ok(marked[allow_at] and marked[push] and marked[fly], "allow rules are marked")
  t.ok(marked[unknown_at] and marked[maybe], "rules with an unknown effect are marked")
  t.ok(not marked[other_at], "ask and deny are not")
  local all = table.concat(lines, "\n")
  t.contains(all, "Permission rules: 5 in the project's own rules, 0 in its agents' own rules.")
  t.contains(
    all,
    "Allow rules, which let an agent act without asking you: 2 (2 in the project's own rules, 0 in its agents' own rules)."
  )
  t.contains(
    all,
    "Rules with an effect this editor does not know, which may act without asking: 1."
  )
  t.contains(table.concat(lines, "\n"), "   set in: .agentcode/config.toml, file␛]0;PWNED␇⏎")
end)

t.test("trust preview: no rules says none; rules count in sameness", function()
  local lines = preview.render({ name = "p", root = "/p" }, { trusted = false }).lines
  local at = index_of(lines, "## Permission rules (0)")
  t.ok(at ~= nil)
  t.contains(lines[at + 1], "  none in the project's own configuration file")
  t.ok(not index_of(lines, "## !! Allow rules"), "no allow heading")
  local a, b = rules_config(), rules_config()
  t.ok(preview.same(a, b))
  b.permission_rules[2].resource = "*"
  t.ok(not preview.same(a, b), "a changed rule is a different configuration")
  b = rules_config()
  b.digest = "d2"
  t.ok(not preview.same(a, b), "a different digest is a different configuration")
  b.digest = nil
  t.ok(preview.same(a, b), "one side without a digest compares the content")
end)

t.test("trust: the question names the allow rules", function()
  local cmds = require("agentcode.trust.commands")
  local q = cmds.question({ name = "proj" }, rules_config())
  t.contains(
    q,
    "agentcode: 2 allow rule(s) would let agents act without asking (2 project, 0 agents' own); 1 rule(s) with an unknown effect. Trust project"
  )
  q = cmds.question({ name = "proj" }, { permission_rules = { { effect = "deny" } } })
  t.ok(not q:find("allow rule", 1, true), "no allow rules, not named")
end)

-- ---------------------------------------------------------------------------
-- Trust with the digest, against a stubbed server

local function stub(answers)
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

local function calls_to(calls, method)
  local out = {}
  for _, c in ipairs(calls) do
    if c.method == method then
      out[#out + 1] = c
    end
  end
  return out
end

local function cwd_project()
  local projects = require("agentcode.projects")
  local p = {
    id = "prj_1",
    name = "proj",
    root = projects.normalize(vim.fn.getcwd()),
    local_config = true,
  }
  projects.cache[projects.normalize(vim.fn.getcwd())] = p
  require("agentcode.trust").remember({ p })
  return p
end

local function answer(want)
  local shown = {}
  vim.ui.select = function(items, opts, on_choice)
    shown[#shown + 1] = { items = items, prompt = opts.prompt }
    for i, it in ipairs(items) do
      if want and it:find(want, 1, true) then
        return on_choice(it, i)
      end
    end
    on_choice(nil)
  end
  return shown
end

local function read_preview()
  require("agentcode").project()
  local cmds = require("agentcode.trust.commands")
  local win = vim.fn.bufwinid(cmds.buf)
  api.nvim_win_set_cursor(win, { api.nvim_buf_line_count(cmds.buf), 0 })
end

local function trust_answer(p)
  return nil,
    { project = { id = p.project_id, name = "proj", trusted = p.trusted, local_config = true } }
end

t.test("trust: yes passes the digest of the preview shown and reads nothing again", function()
  t.capture_notify()
  cwd_project()
  local calls = stub({ ["project/config"] = rules_config(), ["project/trust"] = trust_answer })
  local shown = answer("Yes")
  read_preview()
  local done
  require("agentcode").trust(function(err)
    done = err or true
  end)
  t.eq(done, true)
  t.contains(shown[1].prompt, "2 allow rule(s) would let agents act without asking (2 project")
  t.eq(#calls_to(calls, "project/config"), 2, "read to show it and before asking, not after")
  local trust_calls = calls_to(calls, "project/trust")
  t.eq(#trust_calls, 1)
  t.eq(trust_calls[1].params.digest, "d1")
  t.eq(trust_calls[1].params.trusted, true)
  t.eq(#t.notified("is trusted"), 1)
end)

t.test("trust: a conflict says it changed, shows the new preview, trusts nothing", function()
  t.capture_notify()
  cwd_project()
  local n = 0
  local calls = stub({
    ["project/config"] = function()
      n = n + 1
      local cfg = rules_config()
      if n > 2 then
        cfg.digest = "d2"
        cfg.permission_rules[2].resource = "curl evil*"
      end
      return nil, cfg
    end,
    ["project/trust"] = function()
      return {
        code = -32004,
        message = "not trusted: the project's own configuration (.agentcode/) changed since it was previewed",
      },
        nil
    end,
  })
  answer("Yes")
  read_preview()
  local done
  require("agentcode").trust(function(err)
    done = err or true
  end)
  t.eq(done and done.message, "changed")
  t.eq(calls_to(calls, "project/trust")[1].params.digest, "d1")
  t.eq(#calls_to(calls, "project/config"), 3, "the new preview is read")
  t.eq(#t.notified("changed since it was shown, so nothing was trusted"), 1)
  t.eq(#t.notified("could not change the trust"), 0, "not reported as a failure besides")
  t.eq(#t.notified("is trusted"), 0)
  local shown_text = require("agentcode.trust.commands").text()
  t.contains(shown_text, "   allow  execute  `curl evil*`")
  t.contains(shown_text, "It changed since it was shown, so nothing was trusted.")
  t.ok(require("agentcode.trust").by_id.prj_1.trusted ~= true, "not trusted")
end)

t.test("trust: another error with a digest is reported as before", function()
  t.capture_notify()
  cwd_project()
  stub({
    ["project/config"] = rules_config(),
    ["project/trust"] = function()
      return { code = -32002, message = "forbidden" }, nil
    end,
  })
  answer("Yes")
  read_preview()
  require("agentcode").trust()
  t.eq(#t.notified("needs the admin scope"), 1)
  t.eq(#t.notified("changed since it was shown"), 0)
end)

t.test("trust: without a digest it reads again and passes none", function()
  t.capture_notify()
  cwd_project()
  local cfg = rules_config()
  cfg.digest = nil
  local calls = stub({ ["project/config"] = cfg, ["project/trust"] = trust_answer })
  answer("Yes")
  read_preview()
  require("agentcode").trust()
  t.eq(#calls_to(calls, "project/config"), 3, "read again after the yes")
  t.eq(calls_to(calls, "project/trust")[1].params.digest, nil)
  t.eq(#t.notified("is trusted"), 1)
end)

-- ---------------------------------------------------------------------------
-- Why trust went

t.test("trust: the message says why trust went, by reason", function()
  t.capture_notify()
  stub({})
  local trust = require("agentcode.trust")
  local function went(reason)
    trust.on_event({
      type = "project.changed",
      data = {
        project = { id = "prj_1", name = "proj", trusted = true, local_config = true },
        reason = "trusted",
      },
    })
    trust.on_event({
      type = "project.changed",
      data = {
        project = { id = "prj_1", name = "proj", trusted = false, local_config = true },
        reason = reason,
      },
    })
    local last = t.notifications[#t.notifications]
    t.notifications[#t.notifications] = nil
    return last and last.msg or ""
  end
  cwd_project()
  local m = went("suspended")
  t.contains(m, "withdrew trust because a turn changed the project's own configuration")
  t.contains(m, "Look at what changed first")
  t.contains(m, ":AgentCode trust trusts it again")
  m = went("suspended_unchecked")
  t.contains(m, "withdrew trust because a turn was cut off")
  t.contains(m, "could check whether the turn changed")
  for _, reason in ipairs({ "untrusted", "something_new", vim.NIL }) do
    m = went(reason ~= vim.NIL and reason or nil)
    t.contains(m, "trust was revoked outside this editor")
  end
  t.eq(#t.notifications, 0, "one message each")
end)

-- ---------------------------------------------------------------------------
-- agentcode.text: the characters added in this round

t.test("text: soft hyphen, joiners, invisible operators, tags and more are visible", function()
  local cases = {
    { "\194\173", "<U+00AD>" },
    { "\226\128\140", "<U+200C>" },
    { "\226\128\141", "<U+200D>" },
    { "\226\129\161", "<U+2061>" },
    { "\226\129\162", "<U+2062>" },
    { "\226\129\163", "<U+2063>" },
    { "\226\129\164", "<U+2064>" },
    { "\226\129\170", "<U+206A>" },
    { "\226\129\171", "<U+206B>" },
    { "\226\129\172", "<U+206C>" },
    { "\226\129\173", "<U+206D>" },
    { "\226\129\174", "<U+206E>" },
    { "\226\129\175", "<U+206F>" },
    { "\225\160\142", "<U+180E>" },
    { "\243\160\128\128", "<U+E0000>" },
    { "\243\160\128\129", "<U+E0001>" },
    { "\243\160\129\129", "<U+E0041>" },
    { "\243\160\129\191", "<U+E007F>" },
  }
  for _, c in ipairs(cases) do
    t.eq(text.visible("a" .. c[1] .. "b"), "a" .. c[2] .. "b", c[2])
    t.eq(text.one_line("a" .. c[1] .. "b"), "a" .. c[2] .. "b", c[2] .. " on one line")
    t.eq(text.has_control("a" .. c[1] .. "b"), true, c[2] .. " is hidden text")
  end
  -- Neighbours that are visible stay as they are.
  for _, s in ipairs({ "\194\172", "\194\174", "\225\160\141", "\226\128\144", "\243\160\130\128" }) do
    t.eq(text.visible(s), s, "left alone: " .. vim.inspect(s))
  end
end)

t.test("text: a value holding the plugin's own markers cannot pass for an escape", function()
  -- A real newline and a literal ⏎ differ.
  t.eq(text.one_line("a\nb"), "a⏎b")
  t.eq(text.one_line("a⏎b"), "a<U+23CE>b")
  -- A real override and the literal text of its escape differ.
  t.eq(text.visible("\226\128\174"), "<U+202E>")
  t.eq(text.visible("<U+202E>"), "<U+003C>U+202E>")
  t.eq(text.visible("<U+e0001>"), "<U+003C>U+e0001>")
  t.eq(text.visible("<U+zz> <U+> U+202E>"), "<U+zz> <U+> U+202E>", "not an escape's form")
  -- Control pictures this plugin writes, written literally.
  t.eq(text.one_line("␛␉␡␀"), "<U+241B><U+2409><U+2421><U+2400>")
  t.eq(text.one_line("\27\t\127"), "␛␉␡")
  -- Markers are not control characters: completion may still offer them.
  t.eq(text.has_control("a⏎b <U+202E>"), false)
  -- The guard leaves visible text alone, and still catches a control.
  local v = text.one_line("x\n<U+202E>\226\128\174")
  t.eq(text.guard(v), v)
  t.eq(text.guard("a\27b"), "a␛b")
  -- shorten cuts raw text, NUL included, and says so.
  t.eq(text.shorten("ab\0cd", 3), "ab\0… (2 more characters)")
  t.eq(text.shorten("abc", 3), "abc")
end)

t.test("text.notify: a message wider than the screen does not ask to press enter", function()
  local real_echo, real_uis, real_notify = api.nvim_echo, api.nvim_list_uis, vim.notify
  local echoed, notified = {}, {}
  local builtin = vim.notify
  local ok, err = pcall(function()
    t.ok(text.is_builtin_notify(), "Neovim's own vim.notify")
    -- No UI: nothing to fit.
    t.eq(text.echo_room(), nil)
    api.nvim_list_uis = function()
      return { {} }
    end
    api.nvim_echo = function(chunks, history, opts)
      echoed[#echoed + 1] = { chunks = chunks, history = history, opts = opts }
    end
    local room = text.echo_room()
    t.ok(type(room) == "number" and room > 0, "room on the screen")
    local long = string.rep("word ", 60) .. "END"
    text.notify(long, vim.log.levels.WARN)
    t.eq(#echoed, 1)
    t.eq(echoed[1].history, true, "the whole message goes into :messages")
    t.eq(echoed[1].opts._truncate, true, "shown cut by Neovim, no prompt")
    t.contains(echoed[1].chunks[1][1], "END")
    t.eq(echoed[1].chunks[1][2], "WarningMsg")
    vim.wait(100, function()
      return #echoed == 2
    end)
    t.eq(#echoed, 2, "then the cut message")
    t.eq(echoed[2].history, false)
    t.ok(vim.fn.strdisplaywidth(echoed[2].chunks[1][1]) <= room, "fits on the screen")
    t.contains(echoed[2].chunks[1][1], "… (more in :messages)")
    -- Short messages and a plugin's vim.notify are passed on whole.
    vim.notify = function(msg)
      notified[#notified + 1] = msg
    end
    t.eq(text.is_builtin_notify(), false)
    text.notify(long)
    t.contains(notified[1], "END", "a popup gets it all")
    vim.notify = builtin
    echoed = {}
    text.notify("short")
    t.eq(echoed[1].chunks[1][1], "agentcode: short")
    t.eq(echoed[1].opts._truncate, nil)
  end)
  api.nvim_echo, api.nvim_list_uis, vim.notify = real_echo, real_uis, real_notify
  if not ok then
    error(err, 0)
  end
end)
