-- Trusting a project: each agent's own permission rules in the preview
-- (allow first, as acting without asking, hostile text inert), an agent
-- with many rules listed in full, the warning for an agent that defaults
-- to full access or auto, the summary and the question counting both,
-- and the fallback for an older server that sends only a flag.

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
local FORGED = "\n       #9 deny  execute  `**`"
local RLO = "\226\128\174"
local ZWJ = "\226\128\141"
local TAG = "\243\160\128\129"
local LITERAL = "⏎<U+202E>"

local function hostile(tag)
  return tag .. ESC .. FORGED .. RLO .. ZWJ .. TAG .. LITERAL
end

local FILE = ".agentcode/agents/builder.md"

local function rule(action, resource, effect, file)
  return { file = file or FILE, action = action, resource = resource, effect = effect }
end

local function agent_config()
  return {
    trusted = false,
    digest = "d1",
    files = {
      { path = ".agentcode/config.toml", kind = "config" },
      { path = FILE, kind = "agent" },
    },
    permission_rules = {
      rule("fetch", "https://*", "allow", ".agentcode/config.toml"),
    },
    agents = {
      {
        id = "builder",
        file = FILE,
        driver = "mock",
        permission_mode = "full_access",
        permission_rules = true,
        rules = {
          rule("edit", "secrets/**", "deny"),
          rule("execute", hostile("make"), "allow"),
          rule(hostile("act"), "**", "ask"),
          rule("fetch", "*", "maybe"),
          rule("read", "**", "allow", hostile("rfile")),
        },
      },
      { id = "quiet", file = ".agentcode/agents/quiet.md", permission_rules = false },
    },
  }
end

local function index_of(lines, needle, from)
  for i = from or 1, #lines do
    if lines[i]:find(needle, 1, true) then
      return i
    end
  end
  return nil
end

local function marked_set(shown)
  local marked = {}
  for _, n in ipairs(shown.problems) do
    marked[n] = true
  end
  return marked
end

t.test("trust preview: an agent's own rules, allow first, hostile text inert", function()
  local shown = preview.render({ name = "p", root = "/p" }, agent_config())
  local lines = shown.lines
  for i, line in ipairs(lines) do
    t.ok(not text.has_control(line), "nothing hidden on line " .. i)
    t.ok(not line:find("\27", 1, true), "no ESC on line " .. i)
    t.ok(not line:find(ZWJ, 1, true), "no zero-width joiner on line " .. i)
    t.ok(not line:find(TAG, 1, true), "no tag character on line " .. i)
    t.ok(not line:find(RLO, 1, true), "no direction override on line " .. i)
    t.ok(vim.trim(line) ~= "#9 deny  execute  `**`", "no forged rule line")
    t.ok(not line:find("more characters", 1, true), "nothing is shortened")
  end
  local agent = index_of(lines, "- agent `builder`")
  local quiet = index_of(lines, "- agent `quiet`")
  t.ok(agent ~= nil and quiet ~= nil and agent < quiet)
  local head = index_of(
    lines,
    "    its own permission rules (5, all listed; numbered in its order, the last rule that matches decides):",
    agent
  )
  local allow = index_of(
    lines,
    "    !! ALLOW WITHOUT ASKING (2): this agent may do these without asking you",
    agent
  )
  local unknown = index_of(
    lines,
    "    !! effect this editor does not know (1): these may let this agent act without asking",
    agent
  )
  local other = index_of(lines, "    ask first or deny (2):", agent)
  t.ok(head and allow and unknown and other, "every heading")
  t.ok(head < allow and allow < unknown and unknown < other and other < quiet, "in order")
  -- Each rule exact and visible, with its number in the agent's order.
  local make =
    index_of(lines, "       #2 allow  execute  `make␛]0;PWNED␇⏎       #9 deny", agent)
  t.ok(make ~= nil and make > allow and make < unknown, "the hostile allow rule")
  t.contains(
    lines[make],
    "<U+202E><U+200D><U+E0001><U+23CE><U+003C>U+202E>`",
    "invisible characters and literal markers distinguishable"
  )
  local read = index_of(lines, "       #5 allow  read  `**`", agent)
  t.ok(read ~= nil and read > make and read < unknown, "allow rules in their order")
  local maybe = index_of(lines, "       #4 maybe  fetch  `*`", agent)
  t.ok(maybe ~= nil and maybe > unknown and maybe < other, "an unknown effect, apart")
  local deny = index_of(lines, "       #1 deny  edit  `secrets/**`", agent)
  local ask = index_of(lines, "       #3 ask  act␛]0;PWNED␇⏎", agent)
  t.ok(deny ~= nil and deny > other and ask ~= nil and ask > deny and ask < quiet, "ask and deny")
  -- Allow rules, unknown effects and the warning are marked; ask and
  -- deny are not.
  local marked = marked_set(shown)
  for _, n in ipairs({ allow, make, read, unknown, maybe }) do
    t.ok(marked[n], "marked: " .. lines[n])
  end
  for _, n in ipairs({ head, other, deny, ask }) do
    t.ok(not marked[n], "not marked: " .. lines[n])
  end
  local warn = index_of(lines, "    !! WARNING: it defaults to full access", agent)
  t.ok(warn ~= nil and warn < head and marked[warn], "the warning, marked, before the rules")
  t.contains(lines[warn], "it acts without asking you, whatever the rules say")
  -- An agent without rules says so.
  t.eq(
    lines[index_of(lines, "    its own permission rules", quiet)],
    "    its own permission rules: none"
  )
end)

t.test("trust preview: the summary counts agents' allow rules and open agents", function()
  local shown = preview.render({ name = "p", root = "/p" }, agent_config())
  local lines = shown.lines
  local marked = marked_set(shown)
  local all = table.concat(lines, "\n")
  t.contains(all, "Permission rules: 1 in the project's own rules, 5 in its agents' own rules.")
  local want = {
    "Allow rules, which let an agent act without asking you: 3 (1 in the project's own rules, 2 in its agents' own rules).",
    "Agents that default to full access or auto, which act without asking you: 1.",
    "Rules with an effect this editor does not know, which may act without asking: 1.",
  }
  local summary = index_of(lines, "## Summary")
  t.ok(summary ~= nil and summary > index_of(lines, "## MCP servers"), "the summary comes last")
  for _, w in ipairs(want) do
    local top = index_of(lines, w)
    t.ok(top ~= nil and top < summary, "at the top: " .. w)
    local bottom = index_of(lines, w, summary)
    t.ok(bottom ~= nil, "above the question: " .. w)
    t.ok(marked[top] and marked[bottom], "marked: " .. w)
  end
  t.ok(not index_of(lines, "cannot be listed"), "every rule is listed")

  -- The question counts the same, before the project's name.
  local q = require("agentcode.trust.commands").question({ name = "proj" }, agent_config())
  t.contains(
    q,
    "agentcode: 3 allow rule(s) would let agents act without asking (1 project, 2 agents' own); 1 agent(s) default to full access or auto and do not ask; 1 rule(s) with an unknown effect. Trust project proj?"
  )

  -- Nothing to count: nothing named, and the counts say zero.
  local plain = { agents = { { id = "a", file = "a.md", permission_mode = "plan" } } }
  q = require("agentcode.trust.commands").question({ name = "proj" }, plain)
  t.eq(q:sub(1, 26), "agentcode: Trust project p")
  local c = rules.counts(plain)
  t.eq({ c.allow, c.open, c.unknown, c.unlisted }, { 0, 0, 0, 0 })
  all = table.concat(preview.render({}, plain).lines, "\n")
  t.contains(all, "Agents that default to full access or auto, which act without asking you: 0.")
  t.ok(not all:find("WARNING", 1, true), "plan asks: no warning")
end)

t.test("trust preview: auto warns, an unknown mode warns, inert", function()
  local cfg = {
    agents = {
      { id = "a", file = "a.md", permission_mode = "auto" },
      { id = "b", file = "b.md", permission_mode = hostile("yolo") },
      { id = "c", file = "c.md", permission_mode = "accept_edits" },
    },
  }
  local shown = preview.render({}, cfg)
  local lines = shown.lines
  local marked = marked_set(shown)
  local a = index_of(lines, "    !! WARNING: it defaults to auto: its own harness decides")
  t.ok(a ~= nil and marked[a] and a < index_of(lines, "- agent `b`"), "auto warns")
  local b = index_of(lines, "    !! WARNING: `yolo␛]0;PWNED␇⏎")
  t.ok(b ~= nil and marked[b], "an unknown mode warns")
  t.contains(lines[b], "is a permission mode this editor does not know")
  t.ok(not text.has_control(lines[b]))
  t.ok(not index_of(lines, "WARNING", index_of(lines, "- agent `c`")), "accept_edits: none")
  t.eq(rules.counts(cfg).open, 1, "only full access and auto are counted as not asking")
end)

t.test("trust preview: an older server's flag says the rules cannot be listed", function()
  local cfg = {
    agents = {
      { id = "old", file = hostile(".agentcode/agents/old.md"), permission_rules = true },
      { id = "none", file = "none.md", permission_rules = false },
    },
  }
  local shown = preview.render({}, cfg)
  local lines = shown.lines
  local marked = marked_set(shown)
  local at = index_of(lines, "    !! has permission rules (they allow, ask for or deny actions)")
  t.ok(at ~= nil and marked[at] and marked[at + 1], "said, marked")
  t.contains(
    lines[at + 1],
    "cannot be read. Read its file: .agentcode/agents/old.md␛]0;PWNED␇⏎"
  )
  t.ok(not text.has_control(lines[at + 1]))
  t.ok(at < index_of(lines, "- agent `none`"), "under its own agent")
  local note = "Agents with permission rules that cannot be listed here: 1 (read their files)."
  local top = index_of(lines, note)
  t.ok(top ~= nil and marked[top], "counted at the top")
  t.ok(index_of(lines, note, top + 1) ~= nil, "and above the question")
  local q = require("agentcode.trust.commands").question({ name = "proj" }, cfg)
  t.contains(q, "agentcode: 1 agent(s) with rules not listed. Trust project proj?")
end)

t.test("trust preview: rules the server cannot read are never called all listed", function()
  local cfg = {
    problems = {
      {
        message = "agent `part`: permission rule 2 of `permissions` cannot be read",
        file = ".agentcode/agents/part.md",
        key = "permissions",
      },
      {
        message = "agent `cfgpart`: permission rule 1 cannot be read",
        file = ".agentcode/config.toml",
        key = "agents.cfgpart.permissions",
      },
    },
    agents = {
      {
        id = "part",
        file = ".agentcode/agents/part.md",
        permission_rules = true,
        rules = { rule("read", "**", "deny", ".agentcode/agents/part.md") },
      },
      {
        id = "cfgpart",
        file = ".agentcode/config.toml",
        permission_rules = true,
        rules = {},
      },
      {
        id = "whole",
        file = ".agentcode/agents/whole.md",
        permission_rules = true,
        rules = { rule("read", "**", "deny", ".agentcode/agents/whole.md") },
      },
    },
  }
  local shown = preview.render({}, cfg)
  local lines = shown.lines
  local marked = marked_set(shown)
  local part = index_of(lines, "- agent `part`")
  local cfgpart = index_of(lines, "- agent `cfgpart`")
  local whole = index_of(lines, "- agent `whole`")
  local at = index_of(
    lines,
    "    !! its own permission rules: 1 listed, and more that cannot be read are NOT listed",
    part
  )
  t.ok(at ~= nil and at < cfgpart and marked[at] and marked[at + 1], "said under it, marked")
  t.contains(lines[at + 1], "Read its file: .agentcode/agents/part.md")
  local all_listed = index_of(lines, "all listed", part)
  t.ok(all_listed ~= nil and all_listed > whole, "only the whole list says all listed")
  local tail = index_of(lines, "rules that cannot be read are left out", part)
  t.ok(tail ~= nil and tail < cfgpart and marked[tail], "its end says so too")
  t.ok(not index_of(lines, "none is left out"), "never says none is left out")
  local none = index_of(lines, "    !! has permission rules", cfgpart)
  t.ok(none ~= nil and none < whole, "none readable: cannot be listed")
  t.eq(rules.counts(cfg).unlisted, 2, "both counted")
  local q = require("agentcode.trust.commands").question({ name = "proj" }, cfg)
  t.contains(q, "agentcode: 2 agent(s) with rules not listed. Trust project proj?")
end)

t.test("trust preview: the server's own flag for rules it left out is enough", function()
  -- No problem names the agent's rules: only the agent's flag says so.
  local cfg = {
    agents = {
      {
        id = "flagged",
        file = ".agentcode/agents/flagged.md",
        permission_rules = true,
        rules_incomplete = true,
        rules = { rule("read", "**", "deny", ".agentcode/agents/flagged.md") },
      },
      {
        id = "whole",
        file = ".agentcode/agents/whole.md",
        permission_rules = true,
        rules = { rule("read", "**", "deny", ".agentcode/agents/whole.md") },
      },
    },
  }
  local lines = preview.render({}, cfg).lines
  local flagged = index_of(lines, "- agent `flagged`")
  local whole = index_of(lines, "- agent `whole`")
  local at = index_of(
    lines,
    "    !! its own permission rules: 1 listed, and more that cannot be read are NOT listed",
    flagged
  )
  t.ok(at ~= nil and at < whole, "said under the flagged agent")
  t.ok(not index_of(lines, "none is left out"), "never says none is left out")
  t.eq(rules.counts(cfg).unlisted, 1, "counted")
  t.ok(rules.partial(nil, cfg.agents[1]), "without the problems too")
  t.ok(not rules.partial(nil, cfg.agents[2]))
end)

t.test("trust preview: an agent with a mode this editor does not know is counted", function()
  local cfg = {
    agents = {
      { id = "a", file = "a.md", permission_mode = "Full_Access" },
      { id = "b", file = "b.md", permission_mode = "full_access" },
      { id = "c", file = "c.md", permission_mode = "plan" },
    },
  }
  local shown = preview.render({}, cfg)
  local lines = shown.lines
  local marked = marked_set(shown)
  local c = rules.counts(cfg)
  t.eq({ c.open, c.odd_mode }, { 1, 1 })
  local w =
    "Agents with a permission mode this editor does not know, which may act without asking: 1."
  local top = index_of(lines, w)
  local summary = index_of(lines, "## Summary")
  t.ok(top ~= nil and top < summary and marked[top], "at the top, marked")
  local bottom = index_of(lines, w, summary)
  t.ok(bottom ~= nil and marked[bottom], "above the question, marked")
  local q = require("agentcode.trust.commands").question({ name = "proj" }, cfg)
  t.contains(
    q,
    "agentcode: 1 agent(s) default to full access or auto and do not ask; 1 agent(s) with an unknown permission mode. Trust project proj?"
  )
end)

-- ---------------------------------------------------------------------------
-- Many rules, through the window and the question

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

local function many_config(n)
  local list = {}
  for i = 1, n do
    list[i] =
      rule(i % 3 == 0 and "edit" or "execute", "cmd-" .. i, i % 2 == 0 and "deny" or "allow")
  end
  local cfg = agent_config()
  cfg.agents[1].rules = list
  cfg.agents[1].permission_mode = nil
  return cfg
end

t.test("trust: an agent with many rules lists every one; the window scrolls", function()
  t.capture_notify()
  cwd_project()
  local n = 120
  local cfg = many_config(n)
  local shown = preview.render({ name = "p", root = "/p" }, cfg)
  local lines = shown.lines
  for i = 1, n do
    local effect = i % 2 == 0 and "deny" or "allow"
    local action = i % 3 == 0 and "edit" or "execute"
    t.ok(
      index_of(lines, string.format("       #%d %s  %s  `cmd-%d`", i, effect, action, i)) ~= nil,
      "rule " .. i .. " listed"
    )
  end
  t.ok(index_of(lines, "    !! ALLOW WITHOUT ASKING (60): this agent may do these"), "60 allow")
  t.ok(index_of(lines, "    ask first or deny (60):"), "60 deny")
  t.ok(
    index_of(
      lines,
      "    (end of the 120 rules of agent `builder`: none is left out; the window scrolls)"
    ),
    "the end of a long list is said"
  )
  t.ok(index_of(lines, "long lists are listed"), "the header says long lists scroll")

  -- Through :AgentCode trust: longer than the window, so it asks only
  -- once the person has scrolled to the end, and then counts them all.
  local calls = stub({
    ["project/config"] = cfg,
    ["project/trust"] = function(p)
      return nil,
        { project = { id = p.project_id, name = "proj", trusted = p.trusted, local_config = true } }
    end,
  })
  local prompts = {}
  vim.ui.select = function(items, opts, on_choice)
    prompts[#prompts + 1] = opts.prompt
    on_choice(items[1], 1)
  end
  local done
  require("agentcode").trust(function(err)
    done = err or true
  end)
  t.eq(done and done.message, "read first")
  t.eq(#prompts, 0, "not asked before the end was in sight")
  local cmds = require("agentcode.trust.commands")
  local win = vim.fn.bufwinid(cmds.buf)
  t.ok(api.nvim_win_get_height(win) < api.nvim_buf_line_count(cmds.buf), "it scrolls")
  t.eq(vim.wo[win].foldenable and vim.fn.foldclosed(1) ~= -1, false, "nothing folded")
  api.nvim_win_set_cursor(win, { api.nvim_buf_line_count(cmds.buf), 0 })
  require("agentcode").trust(function(err)
    done = err or true
  end)
  t.eq(#prompts, 1, "asked once read")
  t.contains(
    prompts[1],
    "agentcode: 61 allow rule(s) would let agents act without asking (1 project, 60 agents' own)"
  )
  local trust_calls = 0
  for _, c in ipairs(calls) do
    trust_calls = trust_calls + (c.method == "project/trust" and 1 or 0)
  end
  t.eq(trust_calls, 0, "No was answered")
end)

t.test("trust preview: an agent's changed rule is a different configuration", function()
  local a, b = agent_config(), agent_config()
  b.digest = nil
  a.digest = nil
  t.ok(preview.same(a, b))
  b.agents[1].rules[1].effect = "allow"
  t.ok(not preview.same(a, b), "a changed agent rule differs")
  b = agent_config()
  b.digest = nil
  b.agents[1].permission_mode = "ask"
  t.ok(not preview.same(a, b), "a changed default mode differs")
end)
