-- End to end with a second computer: two scratch servers, the test's own
-- relaying the other through a script that stands in for ssh (no real ssh
-- runs). Both computers' checkouts clone a local bare repository, the
-- project's `origin`.

local h = require("real.harness")
local t = require("helpers")

local api = vim.api

local function client()
  return require("agentcode.client")
end

local function machines()
  return require("agentcode.machines")
end

--- Calls a method and waits for its answer.
local function call(method, params)
  local out
  client().call(method, params, function(err, result)
    out = { err = err, result = result }
  end)
  h.wait(function()
    return out ~= nil
  end, method)
  return out.err, out.result
end

--- The project's origin (a bare repository), the other computer, and the
--- plugin set up with the server relaying it. Returns the other computer
--- and its machine id.
local function with_far(env)
  local far = h.far_env(env)
  local bare = env.root .. "/app.git"
  h.git_at({ "init", "-q", "--bare", "-b", "main", bare })
  h.git(env, { "remote", "add", "origin", bare })
  h.git(env, { "push", "-q", "-u", "origin", "main" })
  vim.env.AGENTCODE_SSH = far.ssh
  h.setup(env)
  -- The feed is on (as the session picker turns it on), so the plugin
  -- hears of the machine being added and connecting.
  local fed
  require("agentcode.feed").start(function()
    fed = true
  end)
  h.wait(function()
    return fed
  end, "the server feed")
  local err, added = call("machine/add", {
    name = "far",
    ssh = { host = "far", command = env.bin .. "/agentcode" },
  })
  assert(not err, "machine/add: " .. vim.inspect(err))
  local id = added.machine.id
  h.wait(function()
    return machines().connected(id)
  end, "far to connect")
  return far, id
end

--- `:AgentCode new on=far` and the session it opens.
local function new_on_far(before)
  local ac = require("agentcode")
  vim.cmd("AgentCode new on=far")
  h.wait(function()
    local s = ac.current()
    return s and s ~= before and s.state.sync == "synced" and s.state.session ~= nil
  end, "the session on far to open")
  return ac.current()
end

local function notified(needle)
  return #t.notified(needle) > 0
end

h.test("relay: new on= clones there, then uses the checkout; lists and files", function(env)
  local far, id = with_far(env)
  local ac = require("agentcode")
  local s = new_on_far()
  t.ok(notified("cloning " .. env.root .. "/app.git on far"), "it said it was cloning")
  local checkout = far.home .. "/code/app"
  t.eq(vim.fn.isdirectory(checkout .. "/.git"), 1, "cloned into far's projects directory")
  t.eq((machines().of_session(s)), id)
  t.contains(h.buffer_text(s), "on far")

  -- The session list says where it runs; a session here says nothing.
  local items
  require("agentcode.sessions").list(nil, function(_, list)
    items = list
  end)
  h.wait(function()
    return items ~= nil
  end, "the session list")
  local line
  for _, it in ipairs(items) do
    if it.id == s.id then
      line = require("agentcode.sessions").describe(it)
    end
  end
  t.contains(line, " · on far")

  -- A turn there changes a file in far's checkout: the quickfix list points
  -- into the diff text, and nothing here opens or reloads that path.
  local path = checkout .. "/calc.lua"
  ac.ask("script: permission\nchange things")
  h.wait(function()
    return #s.state:open_requests() == 1
  end, "the turn to wait")
  vim.fn.writefile({ "return 42" }, path)
  s:respond(s.state:open_requests()[1].id, { type = "option", option_id = "allow" })
  h.wait_idle(s)
  h.wait(function()
    return #vim.fn.getqflist() > 0
  end, "the quickfix list")
  local qf = vim.fn.getqflist()
  t.eq(api.nvim_buf_get_name(qf[1].bufnr), "agentcode://changes/" .. s.id)
  t.contains(table.concat(api.nvim_buf_get_lines(qf[1].bufnr, 0, -1, false), "\n"), "+return 42")
  t.eq(vim.fn.bufnr(path), -1, "no buffer for the path here")

  vim.cmd("AgentCode diff")
  h.wait(function()
    return notified("its files are there, not opened here")
  end, "the diff text")
  t.eq(api.nvim_buf_get_name(0), "agentcode://changes/" .. s.id)
  t.eq(vim.fn.bufnr(path), -1, "still no buffer for the path here")
  vim.cmd("silent! tabonly!")

  -- Again on far: the checkout is there now, nothing is cloned.
  local creates = 0
  local real_call = client().call
  client().call = function(method, ...)
    if method == "project/create" then
      creates = creates + 1
    end
    return real_call(method, ...)
  end
  local s2 = new_on_far(s)
  client().call = real_call
  t.eq(creates, 0)
  t.eq(s2.state.session.project_id, s.state.session.project_id)

  -- A session here shows no computer.
  vim.cmd("AgentCode new")
  h.wait(function()
    local c = ac.current()
    return c and c ~= s2 and c.state.sync == "synced" and c.state.session ~= nil
  end, "the session here")
  local here = ac.current()
  t.eq(machines().of_session(here), nil)
  t.eq(h.buffer_text(here):find("on far", 1, true), nil)
end)

h.test("relay: a computer lost and back", function(env)
  local far, id = with_far(env)
  local ac = require("agentcode")
  local s = new_on_far()
  -- A second session there, not opened in this editor yet.
  local cerr, created = call("session/create", {
    project_id = s.state.session.project_id,
    agent_id = "mock",
  })
  assert(not cerr, vim.inspect(cerr))
  local other = created.session.id

  -- far goes away: its ssh connection dies and cannot be made again.
  vim.fn.writefile({}, far.down)
  local pid = tonumber((vim.fn.readfile(far.ssh_pid)[1] or ""):match("%d+"))
  assert(pid, "no ssh pid")
  local uv = vim.uv or vim.loop
  uv.kill(pid, "sigkill")
  h.wait(function()
    return not machines().connected(id)
  end, "far to be lost")
  h.wait(function()
    return h.buffer_text(s):find("far is not connected", 1, true) ~= nil
  end, "the header to say so")
  local summary = { id = s.id, project_id = s.state.session.project_id, status = "idle" }
  t.contains(require("agentcode.sessions").describe(summary), " · on far, not connected")

  -- Opened while far is away: says so instead of loading forever.
  local before = #t.notified("far is not connected")
  local opened
  ac.open_session(other, function(err, o)
    opened = { err = err, s = o }
  end)
  h.wait(function()
    return opened ~= nil
  end, "the session to open")
  local s2 = opened.s
  t.ok(s2, "it opens, to load later")
  t.eq(#t.notified("far is not connected"), before + 1)
  t.contains(h.buffer_text(s2), "far is not connected")
  -- Any call about it reads the same.
  local err = call("agent/list", { machine_id = id })
  t.eq(err and err.message, "far is not connected")

  -- far is back: the session loads by itself.
  vim.fn.delete(far.down)
  call("machine/connect", { machine_id = id })
  h.wait(function()
    return machines().connected(id)
  end, "far to connect again")
  h.wait(function()
    return s2.state.sync == "synced" and s2.state.session ~= nil and not s2.unavailable
  end, "the session to load")
  t.eq(h.buffer_text(s2):find("not connected", 1, true), nil)
  t.contains(h.buffer_text(s2), "on far")
  -- And the one that was open when far went away caught up too.
  h.wait(function()
    return s.state.sync == "synced" and not s.unavailable
  end, "the first session to catch up")
  t.eq(h.buffer_text(s):find("not connected", 1, true), nil)
end)

h.test(
  "relay: a project without a remote cannot run elsewhere; :checkhealth lists far",
  function(env)
    local _, id = with_far(env)
    h.git(env, { "remote", "remove", "origin" })
    vim.cmd("AgentCode new on=far")
    h.wait(function()
      return notified("has no remote (no `origin`), so it runs only on this computer")
    end, "the refusal")
    t.eq(require("agentcode").current(), nil)
    vim.cmd("checkhealth agentcode")
    local text = table.concat(api.nvim_buf_get_lines(0, 0, -1, false), "\n")
    t.contains(text, "agentcode: other computers")
    t.contains(text, "far (ssh far): connected")
    t.ok(id)
  end
)
