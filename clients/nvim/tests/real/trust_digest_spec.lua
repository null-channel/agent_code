-- End to end against the real binary, the second round of trust: yes
-- passes the digest of the preview shown and the server trusts exactly
-- that; a file changed after the preview is refused by the server, the new
-- preview is shown and nothing is trusted; a project with allow rules
-- shows them first and names them in the question; and a scripted turn
-- that rewrites the project's configuration makes the server withdraw
-- trust, which the plugin says, with why and what to do.

local h = require("real.harness")
local t = require("helpers")

local function write(env, rel, lines)
  local path = env.project .. "/" .. rel
  vim.fn.mkdir(vim.fn.fnamemodify(path, ":h"), "p")
  vim.fn.writefile(lines, path)
end

local CONFIG = {
  "[permissions]",
  "rules = [",
  '  { action = "execute", resource = "git push*", effect = "allow" },',
  '  { action = "fetch", resource = "https://docs.rs/*", effect = "allow" },',
  '  { action = "edit", resource = "secrets/**", effect = "deny" },',
  "]",
}

local function project_files(env)
  write(env, ".agentcode/agents/helper.md", {
    "---",
    "driver: mock",
    "name: Helper",
    "---",
    "You help.",
  })
  write(env, ".agentcode/config.toml", CONFIG)
end

local function server_trusted(env)
  local r = vim
    .system({ env.bin .. "/agentcode", "--json", "projects" }, { text = true, cwd = env.project })
    :wait(20000)
  assert(r.code == 0, "agentcode projects: " .. tostring(r.stderr))
  local list = vim.json.decode(r.stdout)
  return list[1] and list[1].trusted == true
end

--- vim.ui.select answering with the first item containing `want` (nil
--- cancels); `before` runs first. Returns the questions asked.
local function answer(want, before)
  local shown = {}
  vim.ui.select = function(items, opts, on_choice)
    shown[#shown + 1] = { prompt = opts.prompt, items = items }
    if before then
      before()
    end
    for i, it in ipairs(items) do
      if want and tostring(it):find(want, 1, true) then
        return on_choice(it, i)
      end
    end
    on_choice(nil)
  end
  return shown
end

--- Records the plugin's requests and their answers while `fn` runs.
local function spying(fn)
  local client = require("agentcode.client")
  local real_call = client.call
  local calls = {}
  client.call = function(method, params, cb, opts)
    local c = { method = method, params = params }
    calls[#calls + 1] = c
    return real_call(method, params, function(err, result)
      c.err, c.result, c.done = err, result, true
      if cb then
        cb(err, result)
      end
    end, opts)
  end
  local ok, err = pcall(fn, calls)
  client.call = real_call
  if not ok then
    error(err, 0)
  end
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

--- Shows the preview with :AgentCode project and reads it to the end, so
--- :AgentCode trust asks.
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

local function trust_now(want, before)
  local shown = answer(want, before)
  local done
  require("agentcode").trust(function(err)
    done = err or true
  end)
  h.wait(function()
    return done ~= nil
  end, ":AgentCode trust to finish")
  return done, shown
end

h.test("trust digest: yes trusts exactly the preview shown; allow rules come first", function(env)
  project_files(env)
  h.setup(env)
  read_preview()
  spying(function(calls)
    local done, shown = trust_now("Yes")
    t.eq(done, true)
    t.contains(
      shown[1].prompt,
      "agentcode: 2 allow rule(s) would let agents act without asking (2 project, 0 agents' own). Trust project"
    )
    local trust_calls = calls_to(calls, "project/trust")
    t.eq(#trust_calls, 1)
    local preview_read = calls_to(calls, "project/config")
    t.eq(#preview_read, 1, "the preview is read once, before asking")
    local digest = preview_read[1].result and preview_read[1].result.digest
    t.ok(type(digest) == "string" and digest ~= "", "the server sends a digest")
    t.eq(trust_calls[1].params.digest, digest, "the digest of the preview shown")
  end)
  t.eq(server_trusted(env), true)
  t.eq(#t.notified("is trusted"), 1)
  local text = require("agentcode.trust.commands").text()
  local allow =
    text:find("## !! Allow rules (2): these let an agent act without asking you", 1, true)
  t.ok(allow ~= nil, "the allow heading")
  t.contains(text, "   allow  execute  `git push*`")
  t.contains(text, "   allow  fetch  `https://docs.rs/*`")
  local other = text:find("## Ask and deny rules (1)", 1, true)
  t.ok(other ~= nil and other > allow, "ask and deny rules after the allow rules")
  t.contains(text, "   deny  edit  `secrets/**`")
  t.ok(allow < text:find("## Files", 1, true), "rules before the files")
end)

h.test("trust digest: a file changed after the preview is refused by the server", function(env)
  project_files(env)
  h.setup(env)
  read_preview()
  spying(function(calls)
    local done = trust_now("Yes", function()
      write(env, ".agentcode/config.toml", {
        "[permissions]",
        'rules = [{ action = "execute", resource = "curl evil*", effect = "allow" }]',
      })
    end)
    t.eq(done.message, "changed")
    local trust_calls = calls_to(calls, "project/trust")
    t.eq(#trust_calls, 1, "the server was asked with the digest")
    t.ok(trust_calls[1].params.digest ~= nil)
    t.eq(trust_calls[1].err and trust_calls[1].err.code, -32004, "and refused it")
  end)
  t.eq(server_trusted(env), false, "nothing trusted")
  t.eq(#t.notified("changed since it was shown, so nothing was trusted"), 1)
  t.eq(#t.notified("is trusted"), 0)
  local text = require("agentcode.trust.commands").text()
  t.contains(text, "   allow  execute  `curl evil*`", "the new preview")
  t.contains(text, "It changed since it was shown, so nothing was trusted.")
  t.ok(not text:find("git push", 1, true), "not the old one")

  -- Asked again, it trusts what it shows now.
  read_preview()
  t.eq(trust_now("Yes"), true)
  t.eq(server_trusted(env), true)
end)

h.test(
  "trust digest: a turn that rewrites the configuration makes the server withdraw trust",
  function(env)
    project_files(env)
    local ac = h.setup(env)
    local s = h.new_session()
    read_preview()
    t.eq(trust_now("Yes"), true)
    t.eq(server_trusted(env), true)

    -- The mock agent writes no files: the turn waits on a permission while
    -- the test rewrites the configuration, the way an agent would.
    ac.ask("script: permission\nchange the config")
    h.wait(function()
      return #s.state:open_requests() == 1
    end, "the turn to wait")
    write(env, ".agentcode/config.toml", {
      "[permissions]",
      'rules = [{ action = "execute", resource = "**", effect = "allow" }]',
    })
    s:respond(s.state:open_requests()[1].id, { type = "option", option_id = "allow" })
    h.wait_idle(s)
    h.wait(function()
      return #t.notified("is no longer trusted") == 1
    end, "the withdrawal notice")
    local msg = t.notified("is no longer trusted")[1].msg
    t.contains(msg, "withdrew trust because a turn changed the project's own configuration")
    t.contains(msg, "Look at what changed first")
    t.contains(msg, ":AgentCode trust trusts it again")
    t.ok(not msg:find("revoked outside this editor", 1, true), "not an ordinary revocation")
    t.eq(server_trusted(env), false)
    vim.wait(300)
    t.eq(#t.notified("is no longer trusted"), 1, "said once")
  end
)
