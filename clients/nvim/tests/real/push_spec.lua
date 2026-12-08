-- End to end: push, automatic push and pull requests against the real
-- server, with a local bare repository as the project's `origin` (nothing
-- reaches the network; there is no `gh` on the test's PATH).

local h = require("real.harness")
local t = require("helpers")

--- Runs a turn that changes files: `change()` runs while the turn waits.
local function turn_changing(s, n, change)
  require("agentcode").ask("script: permission\nchange things " .. n)
  h.wait(function()
    return #s.state:open_requests() == 1
  end, "turn " .. n .. " to wait")
  change()
  s:respond(s.state:open_requests()[1].id, { type = "option", option_id = "allow" })
  h.wait_idle(s, n)
end

local function notified(needle)
  return #t.notified(needle)
end

h.test("push: with changes, with nothing, autopush, a failed automatic push, no gh", function(env)
  local bare = env.root .. "/app.git"
  h.git_at({ "init", "-q", "--bare", "-b", "main", bare })
  h.git(env, { "remote", "add", "origin", bare })
  h.git(env, { "push", "-q", "-u", "origin", "main" })
  local function remote_log()
    return vim.split(vim.trim(h.git_at({ "--git-dir", bare, "log", "--format=%H", "main" })), "\n")
  end
  h.setup(env)
  local s = h.new_session()

  turn_changing(s, 1, function()
    vim.fn.writefile({ "return 1" }, env.project .. "/calc.lua")
  end)
  vim.cmd("AgentCode push first change")
  h.wait(function()
    return notified("and pushed main") > 0
  end, "the push")
  local line = t.notified("and pushed main")[1].msg
  local short = line:match("committed (%x+) and pushed main")
  t.ok(short, line)
  local log = remote_log()
  t.eq(#log, 2)
  t.eq(log[1]:sub(1, #short), short, "the commit is on the remote")
  t.eq(
    vim.trim(h.git_at({ "--git-dir", bare, "log", "-1", "--format=%s", "main" })),
    "first change"
  )
  h.wait(function()
    return h.buffer_text(s):find("pushed main (" .. short, 1, true) ~= nil
  end, "the header to show the push")

  vim.cmd("AgentCode push")
  h.wait(function()
    return notified("nothing to push: main is up to date with its remote") > 0
  end, "nothing to push")

  vim.cmd("AgentCode pr")
  h.wait(function()
    return notified("pull requests need the `gh` program on this computer") > 0
  end, "no gh")

  vim.cmd("AgentCode autopush on")
  h.wait(function()
    return notified("automatic push after each turn: on") > 0
  end, "autopush on")
  h.wait(function()
    return s.state.session.config and s.state.session.config.auto_push == true
  end, "auto_push in the config")
  turn_changing(s, 2, function()
    vim.fn.writefile({ "# Changed" }, env.project .. "/README.md")
  end)
  h.wait(function()
    return #remote_log() == 3
  end, "the automatic push")
  h.wait(function()
    return h.buffer_text(s):find("after the turn", 1, true) ~= nil
  end, "the header to show it")
  t.eq(notified("automatic push of"), 0, "a push that worked is quiet")

  -- The remote goes away: the next automatic push fails, said once.
  vim.fn.rename(bare, bare .. ".gone")
  turn_changing(s, 3, function()
    vim.fn.writefile({ "return 3" }, env.project .. "/calc.lua")
  end)
  h.wait(function()
    return notified("automatic push of") > 0
  end, "the failed push warning")
  t.sleep(300)
  local warnings = t.notified("automatic push of")
  t.eq(#warnings, 1)
  t.eq(warnings[1].level, vim.log.levels.WARN)
  t.contains(h.buffer_text(s), "automatic push of main failed")

  vim.cmd("AgentCode autopush off")
  h.wait(function()
    return s.state.session.config.auto_push == false
  end, "autopush off")
end)
