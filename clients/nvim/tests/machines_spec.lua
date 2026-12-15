-- Other computers against a stubbed server: the list and `machine.changed`,
-- the lists showing a session's computer, `new on=`, and files of a
-- relayed session never touched here. One test replays a recorded
-- scenario to show the plugin asks `machine/list` beside it. Push is in
-- push_spec.lua.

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

t.test("machines: listed when the server relays them; a failure is no machines", function()
  local machines = require("agentcode.machines")
  local calls = stub({ ["machine/list"] = { machines = {} } })
  client.server_info = { capabilities = {} }
  machines.refresh()
  t.eq(#calls, 0, "no relaying, no call")
  t.eq(machines.any(), false)

  relaying()
  calls = stub({
    ["machine/list"] = { machines = { FAR } },
    ["project/list"] = { projects = { HERE, THERE } },
  })
  machines.refresh()
  t.eq(calls[1].method, "machine/list")
  t.eq(#calls_to(calls, "server/subscribe"), 1, "the feed starts for machine.changed")
  t.eq(#calls_to(calls, "project/list"), 1, "and the projects are listed")
  t.eq(machines.name("mch_far"), "far")
  t.eq((machines.of_project("prj_there")), "mch_far")
  t.eq((machines.of_project("prj_here")), nil)

  machines._reset()
  calls = stub({
    ["machine/list"] = function()
      return { code = -32601, message = "method not found" }, nil
    end,
  })
  machines.refresh()
  t.eq(machines.any(), false)
  t.eq(machines.loaded, true)
  t.eq(#calls, 1, "nothing else is asked")
end)

t.test("machines: a computer lost and back lists again and reloads its sessions", function()
  t.capture_notify()
  relaying()
  local machines = require("agentcode.machines")
  local feed = require("agentcode.feed")
  with_far()
  feed.active = true
  require("agentcode.projects").remember({ THERE })
  local calls = stub({
    ["project/list"] = { projects = { THERE } },
    ["session/list"] = {
      items = { { id = "ses_far", project_id = "prj_there", agent_id = "mock", status = "idle" } },
    },
    ["session/subscribe"] = function()
      return { code = -32603, message = "not in this test" }, nil
    end,
  })
  local s = require("agentcode.session").new("ses_far")
  require("agentcode.sessions").by_id.ses_far = s
  s.unavailable = "mch_far"
  local relisted = 0
  table.insert(machines.listeners, function(_, again)
    if again then
      relisted = relisted + 1
    end
  end)
  machines.on_changed({ machine = vim.tbl_extend("force", FAR, { status = "disconnected" }) })
  t.eq(relisted, 1)
  t.eq(#calls_to(calls, "session/list"), 1)
  t.eq(#calls_to(calls, "session/subscribe"), 0, "not while it is away")
  t.eq(machines.connected("mch_far"), false)
  machines.on_changed({ machine = vim.tbl_extend("force", FAR, { status = "connecting" }) })
  t.eq(relisted, 1, "connecting after disconnected changes no list")
  machines.on_changed({ machine = FAR })
  t.eq(relisted, 2)
  t.eq(#calls_to(calls, "session/subscribe"), 1, "back: the waiting session subscribes")
  machines.on_changed({ machine = FAR, removed = true })
  t.eq(machines.any(), false)
  table.remove(machines.listeners)
end)

t.test("machines: unavailable reads '<name> is not connected'", function()
  relaying()
  with_far()
  local machines = require("agentcode.machines")
  t.eq(
    machines.not_connected({ code = -32008, message = "raw", data = { machine_id = "mch_far" } }),
    "far is not connected"
  )
  -- Through the real call path: the message is rewritten, the server's kept.
  local rpc_err
  client.call = real.call
  client.state = "ready"
  client.rpc = {
    request = function(_, _, _, cb)
      cb({
        code = -32008,
        message = "machine mch_far is unavailable",
        data = { machine_id = "mch_far" },
      })
    end,
  }
  client.call("agent/list", { machine_id = "mch_far" }, function(err)
    rpc_err = err
  end)
  client.rpc = nil
  client.state = "stopped"
  t.eq(rpc_err.message, "far is not connected")
  t.eq(rpc_err.server_message, "machine mch_far is unavailable")
end)

t.test("machines: a session that cannot load says so once and shows it", function()
  t.capture_notify()
  relaying()
  with_far()
  require("agentcode.projects").remember({ THERE })
  stub({
    ["session/subscribe"] = function()
      return { code = -32008, message = "far is not connected", data = { machine_id = "mch_far" } },
        nil
    end,
    ["machine/list"] = { machines = { vim.tbl_extend("force", FAR, { status = "disconnected" }) } },
    ["project/list"] = { projects = { THERE } },
  })
  local opened
  require("agentcode.sessions").open("ses_far", function(err, s)
    opened = { err = err, s = s }
  end)
  t.eq(opened.err, nil, "opened, to load later")
  local s = opened.s
  t.eq(s.unavailable, "mch_far")
  s:subscribe()
  t.eq(#t.notified("far is not connected"), 1, "said once")
  local view = require("agentcode.ui.session").get(s)
  view:flush()
  local text = table.concat(view:lines(), "\n")
  t.contains(text, "far is not connected")
  t.contains(text, "on far")
end)

t.test("machines: pick the five latest across computers or show all including archived", function()
  local sessions = require("agentcode.sessions")
  local items = {}
  for i = 1, 7 do
    items[i] = {
      id = "ses_" .. i,
      project_id = i % 2 == 0 and HERE.id or THERE.id,
      updated_at = "2026-01-0" .. i .. "T00:00:00.000Z",
      archived = i == 7,
    }
  end
  with_far()
  stub({ ["session/list"] = { items = items } })
  local shown
  vim.ui.select = function(choices)
    shown = choices
  end
  sessions.pick()
  t.eq(#shown, 5)
  t.eq(shown[1].id, "ses_6")
  t.eq(shown[5].id, "ses_2")
  sessions.pick(nil, { archived = true })
  t.eq(#shown, 7)
  t.eq(shown[1].id, "ses_7")
end)

t.test("machines: the session list shows the computer, nothing for this one", function()
  relaying()
  with_far()
  require("agentcode.projects").remember({ HERE, THERE })
  local sessions = require("agentcode.sessions")
  local here =
    sessions.describe({ id = "a", project_id = "prj_here", title = "x", status = "idle" })
  local there =
    sessions.describe({ id = "b", project_id = "prj_there", title = "y", status = "idle" })
  t.eq(here:find("on ", 1, true), nil)
  t.contains(there, " · on far")
  with_far({ status = "disconnected" })
  t.contains(
    sessions.describe({ id = "b", project_id = "prj_there", title = "y", status = "idle" }),
    " · on far, not connected"
  )
  -- With no machines nothing is added, whatever is held.
  require("agentcode.machines").list = {}
  t.eq(
    sessions
      .describe({ id = "c", project_id = "prj_unknown", title = "z", status = "idle" })
      :find("on ", 1, true),
    nil
  )
end)

t.test("machines: a project on another computer is never the directory here", function()
  local projects = require("agentcode.projects")
  local root = projects.normalize(vim.fn.getcwd())
  local found = projects.find({
    vim.tbl_extend("force", THERE, { root = root }),
    vim.tbl_extend("force", HERE, { root = "/" }),
  }, root)
  t.eq(found.id, "prj_here")
end)

t.test("new on=: arguments and completion", function()
  local run_on = require("agentcode.run_on")
  t.eq({ run_on.parse({ "codex", "on=far" }) }, { "codex", "far" })
  t.eq({ run_on.parse({ "on=far" }) }, { nil, "far" })
  relaying()
  with_far()
  local m = require("agentcode.machines")
  m.list[#m.list + 1] = { id = "mch_x", name = "has space", status = "connected" }
  m.list[#m.list + 1] = { id = "mch_y", name = "down", status = "disconnected" }
  t.eq(require("agentcode.commands").complete("on=", "AgentCode new on="), { "on=far", "on=mch_x" })
end)

t.test("new on=: the checkout there, else cloned first; agents are that computer's", function()
  t.capture_notify()
  relaying()
  with_far()
  cwd_is(HERE)
  config.set({ default_agent = nil })
  local list = { HERE, THERE }
  local calls = stub({
    ["project/list"] = function()
      return nil, { projects = list }
    end,
    ["session/create"] = { session = { id = "ses_new" } },
    ["session/subscribe"] = function()
      return { code = -32603, message = "not in this test" }, nil
    end,
    ["agent/list"] = { agents = { { id = "mock", name = "Mock", availability = "available" } } },
    ["project/create"] = { project = THERE },
  })
  require("agentcode.sessions").create({ on = "far" })
  t.eq(calls_to(calls, "agent/list")[1].params, { project_id = "prj_there" })
  t.eq(calls_to(calls, "session/create")[1].params.project_id, "prj_there")
  t.eq(#calls_to(calls, "project/create"), 0, "a checkout there: no clone")

  list = { HERE }
  calls = stub({
    ["project/list"] = function()
      return nil, { projects = list }
    end,
    ["session/create"] = { session = { id = "ses_new2" } },
    ["session/subscribe"] = function()
      return { code = -32603, message = "not in this test" }, nil
    end,
    ["agent/list"] = { agents = { { id = "mock", name = "Mock", availability = "available" } } },
    ["project/create"] = { project = THERE },
  })
  require("agentcode.sessions").create({ on = "FAR" })
  t.eq(calls_to(calls, "agent/list")[1].params, { machine_id = "mch_far" })
  local create = calls_to(calls, "project/create")[1]
  t.eq(create.params.url, "git@github.com:me/app.git")
  t.eq(create.params.machine_id, "mch_far")
  t.eq(create.opts.timeout_ms, 0, "no time limit on a clone")
  t.eq(#t.notified("cloning git@github.com:me/app.git on far"), 1)
  t.eq(calls_to(calls, "session/create")[1].params.project_id, "prj_there")
end)

t.test("new on=: no remote, an unknown computer, one not connected", function()
  t.capture_notify()
  relaying()
  with_far()
  cwd_is({ id = "prj_plain", name = "plain", root = "/x" })
  local calls = stub({ ["project/list"] = { projects = {} } })
  local function try(on)
    local got
    require("agentcode.sessions").create({ agent = "mock", on = on }, function(err)
      got = err
    end)
    return got
  end
  t.ok(try("far"))
  t.eq(#t.notified("plain has no remote (no `origin`), so it runs only on this computer"), 1)
  t.ok(try("nowhere"))
  t.eq(#t.notified("no computer named nowhere; connected: far"), 1)
  with_far({ status = "disconnected" })
  t.ok(try("far"))
  t.eq(#t.notified("far is not connected"), 1)
  t.eq(#calls_to(calls, "session/create"), 0)
  client.server_info = { capabilities = {} }
  t.ok(try("far"))
  t.eq(#t.notified("does not relay other computers"), 1)
end)

t.test("files elsewhere: review shows the diff text, never a file here", function()
  t.capture_notify()
  relaying()
  with_far()
  require("agentcode.projects").remember({ THERE })
  local root = vim.fn.tempname()
  vim.fn.mkdir(root, "p")
  local local_path = root .. "/calc.lua"
  vim.fn.writefile({ "old" }, local_path)
  vim.cmd.edit(local_path)
  local buf = api.nvim_get_current_buf()
  local s = current_session("prj_there", { workspace = { path = root } })
  local fired
  api.nvim_create_autocmd("User", {
    pattern = "AgentCodeFilesChanged",
    once = true,
    callback = function(ev)
      fired = ev.data
    end,
  })
  local files = {
    {
      path = "calc.lua",
      change = "modified",
      added = 1,
      removed = 1,
      unified = "--- a/calc.lua\n+++ b/calc.lua\n@@ -1 +1 @@\n-old\n+new\n",
    },
  }
  vim.fn.writefile({ "changed here meanwhile" }, local_path)
  require("agentcode.ui.review").apply_changes(s, nil, files, { title = "Turn 1 changed 1 file" })
  local qf = vim.fn.getqflist()
  t.eq(#qf, 1)
  t.eq(api.nvim_buf_get_name(qf[1].bufnr), "agentcode://changes/ses_cur")
  t.contains(table.concat(api.nvim_buf_get_lines(qf[1].bufnr, 0, -1, false), "\n"), "+new")
  t.eq(api.nvim_buf_get_lines(buf, 0, -1, false), { "old" }, "the buffer here was not reloaded")
  t.eq(fired.paths, {})
  t.eq(fired.machine_id, "mch_far")

  -- :AgentCode diff shows the text and says why; the file here is not read.
  s.state.turns = {
    {
      id = "trn_1",
      index = 0,
      status = "completed",
      checkpoint = { before = "c1", after = "c2" },
      usage = { changes = { files = 1 } },
    },
  }
  local calls = stub({ ["workspace/diff"] = { files = files } })
  local view
  require("agentcode.ui.diff").open(s, {}, function(_, v)
    view = v
  end)
  t.eq(calls[1].params, { session_id = "ses_cur", from = "trn_1", to = "trn_1" })
  t.eq(api.nvim_get_current_buf(), view.buf)
  t.eq(#t.notified("the session runs on far: its files are there, not opened here"), 1)
  t.eq(#vim.tbl_filter(function(w)
    return vim.wo[w].diff
  end, api.nvim_tabpage_list_wins(0)), 0, "no diff mode against a file here")
  vim.fn.delete(root, "rf")
end)

t.test(
  "files elsewhere: ask --quickfix attaches nothing; a selection's path stays as it is here",
  function()
    t.capture_notify()
    relaying()
    with_far()
    require("agentcode.projects").remember({ THERE })
    local s = current_session("prj_there", { workspace = { path = vim.fn.getcwd() } })
    t.eq(require("agentcode")._selection_root(s, api.nvim_get_current_buf()), nil)
    vim.fn.setqflist({ { filename = "x.lua", lnum = 1, text = "x" } })
    local sent
    s.send = function(_, input)
      sent = input
    end
    stub({})
    require("agentcode").ask(nil, nil, { quickfix = true })
    t.eq(#t.notified("the quickfix list names files on this computer; the session runs on far"), 1)
    t.eq(require("agentcode.ui.prompt").attachments or {}, {})
    t.eq(sent, nil)
  end
)

-- With the replayer: a recorded session, and machine/list asked beside it.
t.test("machines: asked beside a recording; nothing else changes with none", function()
  t.capture_notify()
  local dir = vim.fn.tempname()
  vim.fn.mkdir(dir, "p")
  local start = vim.fn.getcwd()
  vim.cmd.cd(dir)
  local projects = require("agentcode.projects")
  local path =
    t.write_transcript(t.with_project_list("permission_allowed", projects.normalize(dir)))
  local ac = require("agentcode")
  ac.setup({ bridge = { cmd = t.replay_cmd(path) }, default_agent = "mock", flush_ms = 10 })
  local calls = {}
  client.call = function(method, params, cb, opts)
    calls[#calls + 1] = method
    return real.call(method, params, cb, opts)
  end
  vim.cmd("AgentCode new")
  t.wait_for(function()
    local s = ac.current()
    return s and s.state.sync == "synced"
  end, "the session to open")
  t.wait_for(function()
    return require("agentcode.machines").loaded
  end, "the machine list")
  t.ok(vim.tbl_contains(calls, "machine/list"))
  t.eq(require("agentcode.machines").any(), false)
  t.eq(#vim.tbl_filter(function(m)
    return m == "project/list"
  end, calls), 1, "no further project list")
  t.eq(vim.tbl_contains(calls, "server/subscribe"), false, "no feed")
  vim.cmd.cd(start)
end)
