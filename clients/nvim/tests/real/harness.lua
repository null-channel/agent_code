-- The end-to-end harness: the real `agentcode` binary (not the replayer) in
-- fresh temporary config, data and runtime directories, with the scripted
-- mock agent and a PATH holding only the binary and git, so no real agent
-- can be found and nothing reaches the network. The project is a temporary
-- git repository.
--
--   local h = require("real.harness")
--   h.test("name", function(env) ... end)
--
-- Every test gets its own environment; afterwards the plugin is reset, any
-- second Neovim is stopped and the server the bridge started is stopped. A
-- failing test prints the server's log.

local t = require("helpers")

local uv = vim.uv or vim.loop

local M = {}

M.wait_ms = tonumber(vim.env.AC_E2E_WAIT_MS or "") or 20000

--- The binary under test.
function M.binary()
  if vim.env.AGENTCODE_BIN and vim.env.AGENTCODE_BIN ~= "" then
    return vim.env.AGENTCODE_BIN
  end
  local target = vim.env.CARGO_TARGET_DIR
  if not target or target == "" then
    target = t.repo_root .. "/target"
  elseif target:sub(1, 1) ~= "/" then
    target = t.repo_root .. "/" .. target
  end
  return target .. "/debug/agentcode"
end

local git_path = vim.fn.exepath("git")
local real_env = {
  HOME = vim.env.HOME,
  PATH = vim.env.PATH,
  XDG_CONFIG_HOME = vim.env.XDG_CONFIG_HOME,
  XDG_DATA_HOME = vim.env.XDG_DATA_HOME,
  XDG_RUNTIME_DIR = vim.env.XDG_RUNTIME_DIR,
  AGENTCODE_MOCK_DRIVER = vim.env.AGENTCODE_MOCK_DRIVER,
  AGENTCODE_CLAUDE_BRIDGE = vim.env.AGENTCODE_CLAUDE_BRIDGE,
  AGENTCODE_SOCKET = vim.env.AGENTCODE_SOCKET,
}

-- Variables a test may set for the servers it starts (the SSH stand-in,
-- git kept away from this machine's configuration), restored afterwards to
-- what they were, absent included.
local extra_keys = {
  "AGENTCODE_SSH",
  "GIT_CONFIG_GLOBAL",
  "GIT_CONFIG_NOSYSTEM",
  "GIT_AUTHOR_NAME",
  "GIT_AUTHOR_EMAIL",
  "GIT_COMMITTER_NAME",
  "GIT_COMMITTER_EMAIL",
  "GIT_TERMINAL_PROMPT",
}
local extra_env = {}
for _, k in ipairs(extra_keys) do
  extra_env[k] = vim.env[k] or false
end

local function mkdir(path)
  vim.fn.mkdir(path, "p", tonumber("700", 8))
  uv.fs_chmod(path, tonumber("700", 8))
end

--- Runs git in the project and fails on error.
function M.git(env, args)
  local cmd = { git_path, "-C", env.project }
  vim.list_extend(cmd, args)
  local r = vim.system(cmd, { text = true }):wait()
  if r.code ~= 0 then
    error("git " .. table.concat(args, " ") .. ": " .. tostring(r.stderr), 2)
  end
  return r.stdout
end

---@class agentcode.TestEnv
---@field root string
---@field home string
---@field config string
---@field data string
---@field runtime string
---@field bin string
---@field project string
---@field nvims integer[] channels of other Neovim instances

--- A fresh installation and project, with this process's environment
--- pointing at it.
---@return agentcode.TestEnv
local env_count = 0

--- A fresh root directory for an environment. Short: the socket path must
--- fit in a sockaddr_un. Under AC_E2E_ROOT when scripts/test sets it, so it
--- can stop servers a killed run left.
local function new_root()
  local root
  if vim.env.AC_E2E_ROOT and vim.env.AC_E2E_ROOT ~= "" then
    env_count = env_count + 1
    root = string.format("%s/%d-%d", vim.env.AC_E2E_ROOT, vim.fn.getpid(), env_count)
  else
    root = vim.fn.tempname()
  end
  mkdir(root)
  return uv.fs_realpath(root) or root
end

--- Another computer for the test's server to relay: its own home, config,
--- data and runtime directories (its server is stopped and its directories
--- removed with the test's), and `ssh`, a script that stands in for the
--- real program. The script ignores the host and runs the command it is
--- given (`<agentcode> connect --stdio`) with this computer's environment,
--- so no real ssh runs. While `down` exists it fails as ssh does when the
--- host cannot be reached; `ssh_pid` holds the pid of the last connection
--- it made (the bridge it became).
---@param env agentcode.TestEnv
---@return table far
function M.far_env(env)
  local root = new_root()
  local far = {
    root = root,
    home = root .. "/home",
    config = root .. "/config",
    data = root .. "/data",
    runtime = root .. "/run",
    ssh = root .. "/ssh",
    down = root .. "/down",
    ssh_pid = root .. "/ssh.pid",
  }
  for _, d in ipairs({ far.home, far.config, far.data, far.runtime }) do
    mkdir(d)
  end
  mkdir(far.config .. "/agentcode")
  vim.fn.writefile(
    { "[server]", 'telemetry_endpoint = ""' },
    far.config .. "/agentcode/config.toml"
  )
  local function q(s)
    return "'" .. s:gsub("'", "'\\''") .. "'"
  end
  vim.fn.writefile({
    "#!/bin/sh",
    "# Stands in for ssh in tests: -T -o BatchMode=yes -- <host> <command...>",
    'while [ "$#" -gt 0 ] && [ "$1" != "--" ]; do shift; done',
    "shift 2",
    "if [ -e " .. q(far.down) .. " ]; then",
    "  echo 'ssh: connect to host far port 22: Connection refused' >&2",
    "  exit 255",
    "fi",
    "echo $$ > " .. q(far.ssh_pid),
    "export HOME=" .. q(far.home),
    "export XDG_CONFIG_HOME=" .. q(far.config),
    "export XDG_DATA_HOME=" .. q(far.data),
    "export XDG_RUNTIME_DIR=" .. q(far.runtime),
    "unset AGENTCODE_SSH AGENTCODE_SOCKET",
    'exec "$@"',
  }, far.ssh)
  uv.fs_chmod(far.ssh, tonumber("755", 8))
  env.others = env.others or {}
  env.others[#env.others + 1] = far
  return far
end

--- Keeps every git the test and its servers run away from this machine's
--- configuration and credentials, with a fixed identity.
function M.isolate_git()
  vim.env.GIT_CONFIG_GLOBAL = "/dev/null"
  vim.env.GIT_CONFIG_NOSYSTEM = "1"
  vim.env.GIT_AUTHOR_NAME = "Test"
  vim.env.GIT_AUTHOR_EMAIL = "test@example.invalid"
  vim.env.GIT_COMMITTER_NAME = "Test"
  vim.env.GIT_COMMITTER_EMAIL = "test@example.invalid"
  vim.env.GIT_TERMINAL_PROMPT = "0"
end

--- Runs git (anywhere) and fails on error.
function M.git_at(args)
  local cmd = { git_path }
  vim.list_extend(cmd, args)
  local r = vim.system(cmd, { text = true }):wait()
  if r.code ~= 0 then
    error("git " .. table.concat(args, " ") .. ": " .. tostring(r.stderr), 2)
  end
  return r.stdout
end

function M.new_env()
  local root = new_root()
  local env = {
    root = root,
    home = root .. "/home",
    config = root .. "/config",
    data = root .. "/data",
    runtime = root .. "/run",
    bin = root .. "/bin",
    project = root .. "/project",
    nvims = {},
  }
  for _, d in ipairs({ env.home, env.config, env.data, env.runtime, env.bin, env.project }) do
    mkdir(d)
  end
  mkdir(env.config .. "/agentcode")
  vim.fn.writefile(
    { "[server]", 'telemetry_endpoint = ""' },
    env.config .. "/agentcode/config.toml"
  )
  assert(uv.fs_symlink(M.binary(), env.bin .. "/agentcode"))
  assert(git_path ~= "", "git is needed for the end-to-end tests")
  assert(uv.fs_symlink(git_path, env.bin .. "/git"))

  vim.env.HOME = env.home
  vim.env.PATH = env.bin
  vim.env.XDG_CONFIG_HOME = env.config
  vim.env.XDG_DATA_HOME = env.data
  vim.env.XDG_RUNTIME_DIR = env.runtime
  vim.env.AGENTCODE_MOCK_DRIVER = "1"
  vim.env.AGENTCODE_CLAUDE_BRIDGE = root .. "/no-such-bridge.mjs"
  vim.env.AGENTCODE_SOCKET = nil

  M.isolate_git()
  M.git(env, { "init", "-q", "-b", "main" })
  M.git(env, { "config", "user.email", "test@example.invalid" })
  M.git(env, { "config", "user.name", "Test" })
  M.git(env, { "config", "commit.gpgsign", "false" })
  vim.fn.writefile({ "# Project", "", "A test project." }, env.project .. "/README.md")
  vim.fn.writefile(
    { "local M = {}", "", "function M.add(a, b)", "  return a + b", "end", "", "return M" },
    env.project .. "/calc.lua"
  )
  mkdir(env.project .. "/src")
  vim.fn.writefile({ "fn main() {}" }, env.project .. "/src/main.rs")
  M.git(env, { "add", "-A" })
  M.git(env, { "commit", "-q", "-m", "initial" })
  vim.cmd.cd(env.project)
  return env
end

--- The bridge command for this environment.
function M.bridge_cmd(env)
  return { env.bin .. "/agentcode", "connect", "--stdio" }
end

--- The plugin set up against this environment.
function M.setup(env, opts)
  local ac = require("agentcode")
  ac.setup(vim.tbl_deep_extend("force", {
    bridge = { cmd = M.bridge_cmd(env) },
    default_agent = "mock",
    flush_ms = 10,
    startup = { reopen = false },
  }, opts or {}))
  return ac
end

--- The pid of the server the bridge started, from its pid file.
function M.server_pid(env)
  local f = io.open(env.runtime .. "/agentcode/agentcode.sock.pid", "r")
  if not f then
    return nil
  end
  local pid = tonumber((f:read("*a") or ""):match("%d+"))
  f:close()
  return pid
end

local function alive(pid)
  local ok, res = pcall(uv.kill, pid, 0)
  return ok and res == 0
end

--- Stops a process: SIGTERM, then SIGKILL after five seconds.
function M.stop_pid(pid)
  if not pid or not alive(pid) then
    return
  end
  pcall(uv.kill, pid, "sigterm")
  if not vim.wait(5000, function()
    return not alive(pid)
  end, 20) then
    pcall(uv.kill, pid, "sigkill")
    vim.wait(2000, function()
      return not alive(pid)
    end, 20)
  end
end

--- Kills the server with SIGKILL and waits until it is gone.
function M.kill_server(env)
  local pid = M.server_pid(env)
  assert(pid, "no server pid file")
  pcall(uv.kill, pid, "sigkill")
  t.wait_for(function()
    return not alive(pid)
  end, "the server to die", 5000)
  return pid
end

--- The server's log, for a failing test.
function M.server_log(env)
  local path = env.data .. "/agentcode/server.log"
  if vim.fn.filereadable(path) == 0 then
    return "(no server log at " .. path .. ")"
  end
  local lines = vim.fn.readfile(path)
  local from = math.max(1, #lines - 200)
  return table.concat(vim.list_slice(lines, from), "\n")
end

-- ---------------------------------------------------------------------------
-- A second Neovim

--- Starts another headless Neovim with the plugin, in the project, set up
--- against the same environment (`opts` go to its setup(); `before` is Lua
--- run before setup). Returns its RPC channel.
function M.spawn_nvim(env, opts, before)
  local chan = vim.fn.jobstart({
    vim.v.progpath,
    "--embed",
    "--headless",
    "-u",
    "NONE",
    "-i",
    "NONE",
    "--cmd",
    "set rtp^=" .. vim.fn.fnameescape(t.plugin_dir) .. " noswapfile",
  }, { rpc = true, cwd = env.project })
  assert(chan > 0, "could not start a second Neovim")
  env.nvims[#env.nvims + 1] = chan
  if before then
    M.remote(chan, before)
  end
  M.remote(
    chan,
    [[
    vim.cmd.runtime("plugin/agentcode.lua")
    require("agentcode").setup(...)
  ]],
    vim.tbl_deep_extend("force", {
      bridge = { cmd = M.bridge_cmd(env) },
      default_agent = "mock",
      flush_ms = 10,
      startup = { reopen = false },
    }, opts or {})
  )
  return chan
end

--- Runs Lua in another Neovim and returns its result.
function M.remote(chan, code, ...)
  return vim.rpcrequest(chan, "nvim_exec_lua", code, { ... })
end

--- Waits until Lua run in another Neovim returns true.
function M.remote_wait(chan, code, what, timeout)
  local last
  local ok = vim.wait(timeout or M.wait_ms, function()
    local okc, res = pcall(M.remote, chan, code)
    last = res
    return okc and res == true
  end, 20)
  if not ok then
    error("timed out waiting for " .. (what or code) .. " (last: " .. vim.inspect(last) .. ")", 2)
  end
end

-- ---------------------------------------------------------------------------
-- Waiting

--- Waits for a condition with the end-to-end timeout.
function M.wait(cond, what, timeout)
  local ok = vim.wait(timeout or M.wait_ms, cond, 10)
  if not ok then
    error("timed out waiting for " .. (what or "a condition"), 2)
  end
end

--- Neovim 0.13 opens the health buffer immediately but writes the report
--- asynchronously. A single plugin's report arrives in one buffer update.
function M.checkhealth()
  vim.cmd("checkhealth agentcode")
  local buf = vim.api.nvim_get_current_buf()
  M.wait(function()
    return vim.api.nvim_buf_line_count(buf) > 1
  end, "the agentcode health report")
  local text = table.concat(vim.api.nvim_buf_get_lines(buf, 0, -1, false), "\n")
  vim.api.nvim_buf_delete(buf, { force = true })
  return text
end

--- Opens a session with `:AgentCode new` and waits until it is loaded.
function M.new_session()
  local ac = require("agentcode")
  vim.cmd("AgentCode new")
  M.wait(function()
    local s = ac.current()
    return s and s.state.sync == "synced" and s.state.session ~= nil
  end, "the session to open")
  return ac.current()
end

--- Waits until the session's latest turn ended and the session is idle.
function M.wait_idle(s, turns)
  M.wait(function()
    local st = s.state
    return #st.turns >= (turns or 1)
      and st.turns[#st.turns].status ~= "running"
      and st.session.status == "idle"
  end, "the turn to end")
end

--- The session buffer's text once the pending redraw is done.
function M.buffer_text(s)
  local view = require("agentcode.ui.session").get(s)
  M.wait(function()
    return not view.scheduled
  end, "the redraw")
  view:flush()
  return table.concat(view:lines(), "\n")
end

-- ---------------------------------------------------------------------------
-- Tests

local current ---@type agentcode.TestEnv|nil

local real_select, real_input = vim.ui.select, vim.ui.input

local function cleanup(env)
  vim.ui.select, vim.ui.input = real_select, real_input
  pcall(vim.cmd, "silent! tabonly!")
  for _, chan in ipairs(env.nvims) do
    pcall(M.remote, chan, "require('agentcode')._reset()")
    pcall(vim.fn.jobstop, chan)
  end
  pcall(require("agentcode")._reset)
  pcall(vim.cmd, "silent! only")
  pcall(vim.cmd, "silent! %bwipeout!")
  -- A turn's quickfix list names buffers just wiped: the next test must
  -- not take it for its own.
  pcall(vim.fn.setqflist, {}, "f")
  M.stop_pid(M.server_pid(env))
  for _, other in ipairs(env.others or {}) do
    M.stop_pid(M.server_pid(other))
  end
  vim.cmd.cd(t.plugin_dir)
  for k, v in pairs(real_env) do
    vim.env[k] = v
  end
  for _, k in ipairs(extra_keys) do
    vim.env[k] = extra_env[k] or nil
  end
  vim.fn.delete(env.root, "rf")
  for _, other in ipairs(env.others or {}) do
    vim.fn.delete(other.root, "rf")
  end
end

--- An end-to-end test: `fn(env)` runs in a fresh environment.
---@param name string
---@param fn fun(env: agentcode.TestEnv)
function M.test(name, fn)
  t.test("real: " .. name, function()
    t.capture_notify()
    local env = M.new_env()
    current = env
    local ok, err = xpcall(fn, debug.traceback, env)
    if not ok then
      local log = M.server_log(env)
      local notes = {}
      for _, n in ipairs(t.notifications) do
        notes[#notes + 1] = tostring(n.msg)
      end
      err = tostring(err)
        .. "\n--- notifications\n"
        .. table.concat(notes, "\n")
        .. "\n--- server log (last 200 lines)\n"
        .. log
    end
    cleanup(env)
    current = nil
    if not ok then
      error(err, 0)
    end
  end)
end

--- The environment of the running test.
function M.env()
  return current
end

return M
