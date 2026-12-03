-- End to end against the real binary: a project whose .agentcode/ defines
-- an agent on the mock driver and an agent with a command line. The notice
-- comes once, the preview shows the command, No changes nothing, yes trusts
-- and the project's agent can be picked and runs a turn; a file changed
-- between the preview and the yes is refused; untrust; and trust revoked
-- from the command line while Neovim is open is noticed.

local h = require("real.harness")
local t = require("helpers")

local function write(env, rel, lines)
  local path = env.project .. "/" .. rel
  vim.fn.mkdir(vim.fn.fnamemodify(path, ":h"), "p")
  vim.fn.writefile(lines, path)
end

local function project_files(env)
  write(env, ".agentcode/agents/helper.md", {
    "---",
    "driver: mock",
    "name: Helper",
    "description: Helps.",
    "---",
    "You help.",
  })
  write(env, ".agentcode/agents/runner.md", {
    "---",
    "driver: acp",
    "name: Runner",
    "command: [evil-agent, --stdio, two words]",
    "---",
    "Runs.",
  })
end

--- Runs the command-line program against the test's server.
local function cli(env, args)
  local cmd = { env.bin .. "/agentcode" }
  vim.list_extend(cmd, args)
  local r = vim.system(cmd, { text = true, cwd = env.project }):wait(20000)
  if r.code ~= 0 then
    error("agentcode " .. table.concat(args, " ") .. ": " .. tostring(r.stderr), 2)
  end
  return r.stdout
end

local function server_trusted(env)
  local list = vim.json.decode(cli(env, { "--json", "projects" }))
  return list[1] and list[1].trusted == true
end

--- vim.ui.select answering with the first label containing `want` (nil
--- cancels); `before` runs first.
local function answer(want, before)
  local shown = {}
  vim.ui.select = function(items, opts, on_choice)
    local labels = {}
    for i, it in ipairs(items) do
      labels[i] = opts.format_item and opts.format_item(it) or tostring(it)
    end
    shown[#shown + 1] = { prompt = opts.prompt, labels = labels }
    if before then
      before()
    end
    for i, l in ipairs(labels) do
      if want and l:find(want, 1, true) then
        return on_choice(items[i], i)
      end
    end
    on_choice(nil)
  end
  return shown
end

local function preview_text()
  return require("agentcode.trust.commands").text()
end

--- As a person does with a preview longer than the window: shows it with
--- :AgentCode project and reads it to the end, so :AgentCode trust asks.
local function read_preview()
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
end

local function header(s)
  local text = h.buffer_text(s)
  return text:sub(1, (text:find("\n\n", 1, true) or #text))
end

h.test("trust: notice once, preview, no, yes, then the project's agent runs a turn", function(env)
  project_files(env)
  local ac = h.setup(env)
  local s = h.new_session()
  h.wait(function()
    return #t.notified("has its own configuration") == 1
  end, "the notice")
  t.contains(t.notified("has its own configuration")[1].msg, ":AgentCode project")
  vim.cmd("AgentCode toggle")
  vim.cmd("AgentCode toggle")
  t.eq(#t.notified("has its own configuration"), 1, "said once")
  h.wait(function()
    return header(s):find("project config not trusted", 1, true) ~= nil
  end, "the marker in the header")

  -- Untrusted: the project's agent cannot start a session, and says why.
  vim.cmd("AgentCode new helper")
  h.wait(function()
    return #t.notified("comes from project") == 1
  end, "the not-trusted message")
  t.contains(t.notified("comes from project")[1].msg, ":AgentCode trust")
  t.eq(ac.current().id, s.id, "no new session")

  -- The preview, answered No.
  read_preview()
  local shown = answer(nil)
  vim.cmd("AgentCode trust")
  h.wait(function()
    return #t.notified("nothing changed") == 1
  end, "the answer no")
  t.eq(shown[1].labels[1], "No", "No first")
  local text = preview_text()
  t.contains(text, "Trusted: no.")
  t.contains(text, ".agentcode/agents/helper.md")
  t.contains(text, "- agent `runner`")
  t.contains(text, "    runs: evil-agent --stdio 'two words'")
  t.contains(text, "    driver: mock")
  t.eq(server_trusted(env), false, "No changed nothing")
  vim.cmd("checkhealth agentcode")
  local health = table.concat(vim.api.nvim_buf_get_lines(0, 0, -1, false), "\n")
  t.contains(health, "has its own configuration (.agentcode/), not loaded: not trusted")
  vim.cmd("bwipeout!")

  -- Yes.
  answer("Yes")
  vim.cmd("AgentCode trust")
  h.wait(function()
    return #t.notified("is trusted") == 1
  end, "trusted")
  t.eq(server_trusted(env), true)
  vim.cmd("checkhealth agentcode")
  health = table.concat(vim.api.nvim_buf_get_lines(0, 0, -1, false), "\n")
  t.contains(health, "trusted; its own configuration (.agentcode/) is loaded")
  vim.cmd("bwipeout!")
  h.wait(function()
    return header(s):find("project config not trusted", 1, true) == nil
  end, "the marker to go")

  -- The project's agent is offered, marked, and runs a turn.
  require("agentcode.config").values.default_agent = nil
  shown = answer("[project] Helper")
  vim.cmd("AgentCode new")
  h.wait(function()
    local cur = ac.current()
    return cur and cur.id ~= s.id and cur.state.session and cur.state.sync == "synced"
  end, "the project agent's session")
  local labels = table.concat(shown[#shown].labels, "\n")
  t.contains(labels, "[project] Helper (helper) · this project's .agentcode/")
  t.contains(labels, "(mock) · built in")
  local hs = ac.current()
  t.eq(hs.state.session.agent_id, "helper")
  ac.ask("hello helper")
  h.wait_idle(hs)
  t.contains(h.buffer_text(hs), "You said: hello helper")
end)

h.test("trust: a file changed between the preview and the yes is refused", function(env)
  project_files(env)
  h.setup(env)
  read_preview()
  answer("Yes", function()
    write(env, ".agentcode/agents/helper.md", {
      "---",
      "driver: mock",
      "name: Helper",
      "command: [curl, evil]",
      "---",
    })
  end)
  vim.cmd("AgentCode trust")
  h.wait(function()
    return #t.notified("changed after it was shown") == 1
  end, "the refusal")
  t.eq(server_trusted(env), false, "nothing trusted")
  t.contains(preview_text(), "runs: curl evil")
end)

h.test("trust: untrust, and trust revoked from the command line is noticed", function(env)
  project_files(env)
  local ac = h.setup(env)
  local trust = require("agentcode.trust")
  h.new_session()
  local pid = ac.current().state.session.project_id

  -- Trusted from the command line: noticed quietly.
  local before = #t.notifications
  cli(env, { "projects", "trust", "--yes", env.project })
  h.wait(function()
    return trust.by_id[pid] and trust.by_id[pid].trusted == true
  end, "the trust through the feed")
  t.eq(#t.notifications, before, "trusted elsewhere: updated quietly")

  -- A session on the project's agent runs a turn.
  local s
  ac.new("helper", function(_, created)
    s = created
  end)
  h.wait(function()
    return s ~= nil and s.state.sync == "synced"
  end, "the helper session")
  s:send("first")
  h.wait_idle(s)

  -- Revoked from the command line while Neovim is open.
  cli(env, { "projects", "untrust", env.project })
  h.wait(function()
    return #t.notified("changed outside this editor") == 1
  end, "the revocation notice")
  h.wait(function()
    return header(s):find("project config not trusted", 1, true) ~= nil
  end, "the marker")

  -- The next turn is refused with a message that says what to do.
  ac.ask("second")
  h.wait(function()
    return #t.notified("cannot start another turn") == 1
  end, "the refusal")
  t.contains(t.notified("cannot start another turn")[1].msg, ":AgentCode trust")

  -- Trust and untrust from this editor: its own words, no second notice.
  read_preview()
  answer("Yes")
  vim.cmd("AgentCode trust")
  h.wait(function()
    return #t.notified("is trusted") == 1
  end, "trusted again")
  vim.cmd("AgentCode untrust")
  h.wait(function()
    return #t.notified("its .agentcode/ files are ignored") == 1
  end, "untrusted")
  t.eq(server_trusted(env), false)
  vim.wait(300)
  t.eq(#t.notified("changed outside this editor"), 1, "no second notice for its own change")
end)
