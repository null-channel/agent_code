-- End to end against the real binary: the session picker on the
-- server-wide feed, rename, archive, delete, fork, the reopen offer at
-- startup, and :AgentCode telemetry.

local h = require("real.harness")
local t = require("helpers")

--- Replaces vim.ui.select with one that records what it shows and answers
--- with `choose(items, labels, opts)` (an index, or nil to cancel).
local function answer_select(choose)
  local shown = {}
  vim.ui.select = function(items, opts, on_choice)
    local labels = {}
    for i, item in ipairs(items) do
      labels[i] = opts.format_item and opts.format_item(item) or tostring(item)
    end
    shown[#shown + 1] = { prompt = opts.prompt, labels = labels }
    local i = choose(items, labels, opts)
    on_choice(i and items[i] or nil, i)
  end
  return shown
end

local function index_of(labels, needle)
  for i, l in ipairs(labels) do
    if l:find(needle, 1, true) then
      return i
    end
  end
  return nil
end

h.test("sessions: live status in the picker, rename, archive, delete", function(env)
  local ac = h.setup(env)
  local feed = require("agentcode.feed")
  local s = h.new_session()
  ac.ask("script: plain\nfirst")
  h.wait_idle(s)
  vim.cmd("AgentCode rename Mine")
  h.wait(function()
    return s.state.session.title == "Mine"
  end, "the title")

  -- Another editor starts a session and leaves it waiting on a request.
  local other = h.spawn_nvim(env)
  h.remote(other, "require('agentcode').new()")
  h.remote_wait(
    other,
    "local s = require('agentcode').current(); return s ~= nil and s.state.sync == 'synced'",
    "the other session"
  )
  local other_id = h.remote(other, "return require('agentcode').current().id")

  -- The picker starts the feed and shows both.
  local shown = answer_select(function()
    return nil
  end)
  vim.cmd("AgentCode sessions")
  h.wait(function()
    return #shown == 1
  end, "the picker")
  t.eq(#shown[1].labels, 2)
  t.ok(index_of(shown[1].labels, "Mine · mock · current"), vim.inspect(shown[1].labels))
  t.ok(feed.active, "the feed is on")

  -- Live: the other session's status arrives through the feed.
  h.remote(other, "require('agentcode').ask('script: permission\\nClean')")
  h.wait(function()
    return feed.sessions[other_id] and feed.sessions[other_id].status == "waiting"
  end, "the waiting status through the feed")
  shown = answer_select(function(_, labels)
    return index_of(labels, "waiting")
  end)
  vim.cmd("AgentCode sessions")
  h.wait(function()
    return ac.current() and ac.current().id == other_id
  end, "the picked session to open")
  t.ok(index_of(shown[1].labels, "◐ waiting"), vim.inspect(shown[1].labels))
  h.wait(function()
    return #ac.current().state:open_requests() == 1
  end, "its open request")

  -- Archive the first session: gone from the default list, kept in `all`.
  require("agentcode.manage").archive(s.id, true)
  h.wait(function()
    return feed.sessions[s.id] and feed.sessions[s.id].archived == true
  end, "archived through the feed")
  shown = answer_select(function()
    return nil
  end)
  vim.cmd("AgentCode sessions")
  h.wait(function()
    return #shown == 1
  end, "the picker")
  t.eq(index_of(shown[1].labels, "Mine"), nil, "archived sessions are left out")
  vim.cmd("AgentCode sessions all")
  h.wait(function()
    return #shown == 2
  end, "the picker with archived sessions")
  t.ok(index_of(shown[2].labels, "Mine · mock · archived"), vim.inspect(shown[2].labels))

  -- Delete it through the manage picker: session, action, confirmation.
  local step = 0
  shown = answer_select(function(_, labels)
    step = step + 1
    if step == 1 then
      return index_of(labels, "Mine")
    elseif step == 2 then
      return index_of(labels, "Delete")
    end
    return index_of(labels, "Yes")
  end)
  vim.cmd("AgentCode sessions manage")
  h.wait(function()
    return feed.sessions[s.id] == nil and require("agentcode.sessions").by_id[s.id] == nil
  end, "the deletion")
  t.contains(shown[3].prompt, "delete Mine")
  local listed
  ac.sessions.list({ archived = true }, function(_, list)
    listed = list
  end)
  h.wait(function()
    return listed ~= nil
  end, "the list")
  t.eq(#listed, 1)
  t.eq(listed[1].id, other_id)
end)

h.test("sessions: fork after a turn", function(env)
  local ac = h.setup(env)
  local s = h.new_session()
  ac.ask("script: plain\none")
  h.wait_idle(s, 1)
  ac.ask("script: plain\ntwo")
  h.wait_idle(s, 2)
  local forked
  ac.fork("1", function(err, f)
    forked = err or f
  end)
  h.wait(function()
    return forked ~= nil
  end, "the fork")
  t.ok(forked.id ~= s.id, "a new session")
  t.eq(ac.current().id, forked.id, "and it is current")
  -- The fork holds the conversation up to turn 1: the history script shows it.
  ac.ask("script: history\nwhat came before?")
  h.wait_idle(forked, 1)
  local text = h.buffer_text(forked)
  t.contains(text, "one")
  t.eq(text:find("1. two", 1, true), nil, "turn 2 is not in the fork")
end)

h.test("startup: offers to reopen the project's most recent session", function(env)
  local ac = h.setup(env)
  local s = h.new_session()
  ac.ask("script: plain\nhello")
  h.wait_idle(s)
  local stub = [[
    _G.asked = nil
    vim.ui.select = function(items, opts, on_choice)
      _G.asked = opts.prompt
      on_choice("Yes")
    end
  ]]
  local other = h.spawn_nvim(env, { startup = { reopen = "ask" } }, stub)
  h.remote_wait(
    other,
    "return require('agentcode.startup').state == 'reopened'",
    "the reopen offer"
  )
  t.contains(h.remote(other, "return _G.asked"), "agentcode: reopen")
  h.remote_wait(
    other,
    "local s = require('agentcode').current(); return s ~= nil and s.state.sync == 'synced'",
    "the session to load"
  )
  t.eq(h.remote(other, "return require('agentcode').current().id"), s.id)
end)

h.test("startup: without a running server it asks nothing and starts nothing", function(env)
  local other = h.spawn_nvim(env, { startup = { reopen = "ask" } })
  h.remote_wait(other, "return require('agentcode.startup').state == 'nothing'", "the check")
  t.eq(h.server_pid(env), nil, "no server was started")
end)

h.test("telemetry: status, preview and log; turning it on asks first", function(env)
  h.setup(env)
  local tel = require("agentcode.telemetry")
  local drawn
  tel.show(nil, function(err)
    drawn = err or true
  end)
  h.wait(function()
    return drawn ~= nil
  end, "the telemetry window")
  local text = table.concat(vim.api.nvim_buf_get_lines(tel.buf, 0, -1, false), "\n")
  t.contains(text, "Telemetry is **off**")
  t.contains(text, "## What the next report would contain")
  t.contains(text, "```json")
  t.contains(text, "## Reports sent")
  local asked
  answer_select(function(_, labels, opts)
    asked = opts.prompt
    return index_of(labels, "No")
  end)
  vim.cmd("AgentCode telemetry on")
  t.contains(asked, "turn telemetry on?")
  t.eq(#t.notified("telemetry unchanged"), 1)
end)
