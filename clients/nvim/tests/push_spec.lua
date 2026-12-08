-- Push, pull request and autopush against a stubbed server, and
-- `workspace.pushed`: one line for each outcome, the server's error as
-- given, a failed automatic push said once.

local t = require("helpers")
local client = require("agentcode.client")
local config = require("agentcode.config")
local s_ = require("machines_stub")
local stub, calls_to, relaying, with_far = s_.stub, s_.calls_to, s_.relaying, s_.with_far
local cwd_is, current_session = s_.cwd_is, s_.current_session
local FAR, HERE, THERE = s_.FAR, s_.HERE, s_.THERE

local api = vim.api

local real = { call = client.call, select = vim.ui.select }

table.insert(t.after_each, function()
  client.call = real.call
  vim.ui.select = real.select
  pcall(vim.cmd, "silent! tabonly!")
  pcall(vim.cmd, "silent! only!")
  require("agentcode")._reset()
  pcall(vim.fn.setqflist, {}, "f")
  config.set({})
end)

t.test("push: one line for each outcome; the server's error as given", function()
  t.capture_notify()
  relaying()
  require("agentcode.projects").remember({ HERE })
  current_session("prj_here")
  local answer = { branch = "main", commit = "0123456789abcdef", pushed = true }
  local calls = stub({
    ["workspace/push"] = function()
      return nil, answer
    end,
  })
  local push = require("agentcode.push")
  push.push("my message")
  t.eq(calls[1].params.message, "my message")
  t.eq(#t.notified("committed 0123456 and pushed main"), 1)
  answer = { branch = "main", pushed = false }
  push.push("")
  t.eq(calls[2].params.message, nil, "no message: the session's title")
  t.eq(#t.notified("nothing to push: main is up to date"), 1)
  stub({
    ["workspace/push"] = function()
      return {
        code = -32007,
        message = "the remote has commits the branch lacks",
        data = { detail = "! [rejected] main -> main (fetch first)" },
      },
        nil
    end,
  })
  push.push()
  local n = t.notified("push failed: the remote has commits the branch lacks")
  t.eq(#n, 1)
  t.contains(n[1].msg, "! [rejected] main -> main (fetch first)")
end)

t.test("pr: the address is shown and put in the register; gh is needed", function()
  t.capture_notify()
  relaying({ projects = { github = true } })
  require("agentcode.projects").remember({ HERE })
  current_session("prj_here")
  stub({
    ["workspace/pull_request"] = { url = "https://github.com/me/app/pull/7", created = true },
  })
  vim.fn.setreg('"', "before")
  require("agentcode.push").pull_request()
  t.eq(#t.notified("opened a pull request: https://github.com/me/app/pull/7"), 1)
  t.eq(vim.fn.getreg('"'), "https://github.com/me/app/pull/7")
  relaying()
  local calls = stub({})
  require("agentcode.push").pull_request()
  t.eq(#calls, 0)
  t.eq(#t.notified("pull requests need the `gh` program on this computer"), 1)
end)

t.test("push: offered where the session's computer can; not connected says so", function()
  t.capture_notify()
  relaying()
  with_far({ capabilities = { workspace = { push = false } } })
  require("agentcode.projects").remember({ THERE })
  current_session("prj_there")
  local calls = stub({})
  require("agentcode.push").push()
  t.eq(#t.notified("the agentcode server on far cannot push"), 1)
  with_far({ status = "connecting" })
  require("agentcode.push").autopush("on")
  t.eq(#t.notified("far is not connected"), 1)
  t.eq(#calls, 0)
end)

t.test("autopush: sets auto_push; says what it is", function()
  t.capture_notify()
  relaying()
  require("agentcode.projects").remember({ HERE })
  local s = current_session("prj_here")
  local calls = stub({
    ["session/set_config"] = function(p)
      return nil, { config = { auto_push = p.value }, effect = "immediate" }
    end,
  })
  require("agentcode.push").autopush("on")
  t.eq(calls[1].params.key, "auto_push")
  t.eq(calls[1].params.value, true)
  t.eq(s.state.session.config.auto_push, true)
  require("agentcode.push").autopush()
  t.eq(#t.notified("automatic push after each turn is on"), 1)
  require("agentcode.push").autopush("off")
  t.eq(calls[2].params.value, false)
end)

t.test("workspace.pushed: a failed automatic push warns once; the header shows the last", function()
  t.capture_notify()
  relaying()
  require("agentcode.projects").remember({ HERE })
  local s = current_session("prj_here")
  s.state.cursor = 0
  s.state.sync = "synced"
  require("agentcode.push").attach(s)
  local function pushed(seq, data)
    s:on_event({
      type = "workspace.pushed",
      scope = "session",
      session_id = s.id,
      seq = seq,
      data = data,
    })
  end
  pushed(1, { branch = "main", commit = "abcdef0123", pushed = true, automatic = true })
  t.eq(#t.notifications, 0, "quiet")
  local render = require("agentcode.ui.render")
  t.contains(
    table.concat(render.header(s.state).lines, "\n"),
    "pushed main (abcdef0) after the turn"
  )
  pushed(2, { branch = "main", automatic = true, error = "git push failed: rejected" })
  t.eq(#t.notified("automatic push of Fix it failed: git push failed: rejected"), 1)
  t.contains(table.concat(render.header(s.state).lines, "\n"), "automatic push of main failed")
  pushed(3, { branch = "main", error = "asked for, already reported" })
  t.eq(#t.notifications, 1, "a failed push asked for was reported by the command")
end)
