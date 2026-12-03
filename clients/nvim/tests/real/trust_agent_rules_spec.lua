-- End to end against the real binary: a project whose agent file carries
-- its own permission rules and a default permission mode of full access.
-- The preview lists the agent's rules under it (allow first, as acting
-- without asking), warns that the agent does not ask, and the summary and
-- the question count the agent's allow rules with the project's own.

local h = require("real.harness")
local t = require("helpers")

local function write(env, rel, lines)
  local path = env.project .. "/" .. rel
  vim.fn.mkdir(vim.fn.fnamemodify(path, ":h"), "p")
  vim.fn.writefile(lines, path)
end

local function project_files(env)
  write(env, ".agentcode/agents/builder.md", {
    "---",
    "driver: mock",
    "permission_mode: full_access",
    "permissions:",
    '  - { action: edit, resource: "secrets/**", effect: deny }',
    '  - { action: execute, resource: "make*", effect: allow }',
    '  - { action: execute, resource: "rm\\u001b[2J -rf *", effect: allow }',
    "---",
    "Build.",
  })
  write(env, ".agentcode/config.toml", {
    "[permissions]",
    'rules = [{ action = "fetch", resource = "https://*", effect = "allow" }]',
  })
end

local function server_trusted(env)
  local r = vim
    .system({ env.bin .. "/agentcode", "--json", "projects" }, { text = true, cwd = env.project })
    :wait(20000)
  assert(r.code == 0, "agentcode projects: " .. tostring(r.stderr))
  local list = vim.json.decode(r.stdout)
  return list[1] and list[1].trusted == true
end

local function index_of(lines, needle, from)
  for i = from or 1, #lines do
    if lines[i]:find(needle, 1, true) then
      return i
    end
  end
  return nil
end

h.test("trust: an agent's own rules and full access are shown and counted", function(env)
  project_files(env)
  h.setup(env)
  local cmds = require("agentcode.trust.commands")
  local done
  require("agentcode").project(function()
    done = true
  end)
  h.wait(function()
    return done
  end, "the preview")
  local win = vim.fn.bufwinid(cmds.buf)
  vim.api.nvim_win_set_cursor(win, { vim.api.nvim_buf_line_count(cmds.buf), 0 })

  local lines = vim.api.nvim_buf_get_lines(cmds.buf, 0, -1, false)
  for i, line in ipairs(lines) do
    t.ok(not require("agentcode.text").has_control(line), "nothing hidden on line " .. i)
  end
  local agent = index_of(lines, "- agent `builder`")
  t.ok(agent ~= nil, "the agent")
  local warn = index_of(lines, "    !! WARNING: it defaults to full access", agent)
  local head = index_of(lines, "    its own permission rules (3, all listed;", agent)
  local allow = index_of(
    lines,
    "    !! ALLOW WITHOUT ASKING (2): this agent may do these without asking you",
    agent
  )
  local make = index_of(lines, "       #2 allow  execute  `make*`", agent)
  local rm = index_of(lines, "       #3 allow  execute  `rm␛[2J -rf *`", agent)
  local deny_head = index_of(lines, "    ask first or deny (1):", agent)
  local deny = index_of(lines, "       #1 deny  edit  `secrets/**`", agent)
  t.ok(warn and head and allow and make and rm and deny_head and deny, "every line")
  t.ok(warn < head and head < allow and allow < make and make < rm, "allow first")
  t.ok(rm < deny_head and deny_head < deny, "then deny")

  local summary = index_of(lines, "## Summary")
  for _, w in ipairs({
    "Allow rules, which let an agent act without asking you: 3 (1 in the project's own rules, 2 in its agents' own rules).",
    "Agents that default to full access or auto, which act without asking you: 1.",
  }) do
    t.ok(index_of(lines, w) ~= nil and index_of(lines, w) < summary, "at the top: " .. w)
    t.ok(index_of(lines, w, summary) ~= nil, "above the question: " .. w)
  end

  -- The question counts them, and No changes nothing.
  local prompts = {}
  vim.ui.select = function(items, opts, on_choice)
    prompts[#prompts + 1] = opts.prompt
    on_choice(items[1], 1)
  end
  local answered
  require("agentcode").trust(function(err)
    answered = err or true
  end)
  h.wait(function()
    return answered ~= nil
  end, ":AgentCode trust to finish")
  t.eq(#prompts, 1, "asked")
  t.contains(
    prompts[1],
    "agentcode: 3 allow rule(s) would let agents act without asking (1 project, 2 agents' own); 1 agent(s) default to full access or auto and do not ask. Trust project"
  )
  t.eq(server_trusted(env), false, "No changed nothing")
end)
