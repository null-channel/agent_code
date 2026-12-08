-- :checkhealth agentcode: the Neovim version, the binary and its version,
-- whether a server answers (without starting one), each agent's state as
-- the server reports it, and, when the working directory's project has its
-- own configuration (.agentcode/), whether that project is trusted.

local M = {}

local function sync_call(method, params, timeout)
  local client = require("agentcode.client")
  local out
  client.call(method, params, function(err, result)
    out = { err, result }
  end)
  vim.wait(timeout or 5000, function()
    return out ~= nil
  end, 10)
  if not out then
    return { message = "no answer" }, nil
  end
  return out[1], out[2]
end

local function neovim(h)
  h.start("agentcode: Neovim")
  local v = vim.version()
  local text = string.format("Neovim %d.%d.%d", v.major, v.minor, v.patch)
  if vim.fn.has("nvim-0.11") == 1 then
    h.ok(text)
  else
    h.error(text .. ": agentcode.nvim needs Neovim 0.11 or newer")
  end
end

local function binary(h, cmd)
  h.start("agentcode: binary")
  local exe = cmd[1]
  local path = vim.fn.exepath(exe)
  if path == "" then
    h.error("`" .. exe .. "` was not found", {
      "Build it with `just build` in the agentcode repository and put target/release on PATH,",
      "or set `bridge = { cmd = { '/path/to/agentcode', 'connect', '--stdio' } }` in setup().",
    })
    return false
  end
  local ok, r = pcall(function()
    return vim.system({ path, "--version" }, { text = true }):wait(5000)
  end)
  if ok and r and r.code == 0 then
    h.ok(path .. ": " .. vim.trim(r.stdout or ""))
  else
    h.warn(path .. ": `--version` failed", { "Is the bridge command the agentcode binary?" })
  end
  h.info("bridge: " .. table.concat(cmd, " "))
  return true
end

local function agents_report(h, agents)
  h.start("agentcode: agents")
  if #agents == 0 then
    h.warn("the server reports no agents", { "See `agentcode doctor`." })
    return
  end
  for _, a in ipairs(agents) do
    local probe = a.probe or {}
    local parts = {
      string.format("%s (%s): %s", a.name or a.id, a.id, tostring(a.availability)),
    }
    if probe.version then
      parts[#parts + 1] = "version " .. probe.version
    end
    if probe.message then
      parts[#parts + 1] = probe.message
    end
    -- The server's words, on one line with control characters visible.
    local text = require("agentcode.text").one_line(table.concat(parts, " · "))
    if a.availability == "available" then
      h.ok(text)
    elseif a.availability == "unknown" then
      h.info(text .. " (not checked yet)")
    elseif a.availability == "not_installed" or a.availability == "unauthenticated" then
      h.warn(text)
    else
      h.error(text)
    end
  end
end

--- The working directory's project, when it has its own configuration
--- (`.agentcode/`): whether it is trusted.
local function project_report(h, projects)
  if not projects then
    return
  end
  local mod = require("agentcode.projects")
  local p = mod.find(projects, mod.normalize(vim.fn.getcwd()))
  if not (p and p.local_config) then
    return
  end
  local one_line = require("agentcode.text").one_line
  h.start("agentcode: project")
  local where = one_line(tostring(p.name) .. " (" .. tostring(p.root) .. ")")
  if p.trusted then
    h.ok(where .. ": trusted; its own configuration (.agentcode/) is loaded", {
      ":AgentCode project shows what it loads; :AgentCode untrust stops trusting it.",
    })
  else
    h.warn(where .. ": has its own configuration (.agentcode/), not loaded: not trusted", {
      ":AgentCode project shows what it would load; :AgentCode trust trusts it after asking.",
    })
  end
end

--- The other computers the server relays (`machine/list`), with their
--- status. `relays` is nil when the handshake was not seen.
local function machines_report(h, relays, list, err)
  h.start("agentcode: other computers")
  if relays == false then
    h.info("this server does not relay other computers")
    return
  end
  if err then
    h.warn("the list of computers failed: " .. tostring(err.message))
    return
  end
  list = list or {}
  if #list == 0 then
    h.info("the server relays other computers; none is added (`agentcode machines add <host>`)")
    return
  end
  local one_line = require("agentcode.text").one_line
  for _, m in ipairs(list) do
    local target = type(m.target) == "table" and type(m.target.ssh) == "table" and m.target.ssh
    local text = tostring(m.name or m.id)
      .. (target and (" (ssh " .. tostring(target.host) .. ")") or "")
      .. ": "
      .. tostring(m.status)
    if m.detail then
      text = text .. " · " .. tostring(m.detail)
    end
    text = one_line(text)
    if m.status == "connected" then
      h.ok(text)
    elseif m.status == "connecting" then
      h.info(text)
    else
      h.warn(text)
    end
  end
end

function M.check()
  local h = vim.health
  local config = require("agentcode.config")
  local client = require("agentcode.client")
  neovim(h)
  h.info("picker: " .. (require("agentcode.pickers").backend() or "vim.ui.select"))
  local cmd = config.bridge_cmd()
  if not binary(h, cmd) then
    return
  end

  h.start("agentcode: server")
  local err, info, agents, projects
  local relays, machines, merr
  if client.state == "ready" and not client.dropped then
    h.ok("this Neovim is connected")
    err, info = sync_call("server/info", nil)
    if not err then
      local aerr, list = sync_call("agent/list", nil)
      err = aerr
      agents = list and list.agents
    end
    if not err then
      local perr, plist = sync_call("project/list", nil)
      projects = not perr and plist and plist.projects or nil
    end
    relays = require("agentcode.machines").enabled()
    if relays and not err then
      local mlist
      merr, mlist = sync_call("machine/list", nil)
      machines = mlist and mlist.machines
    end
  else
    local results
    err, results = require("agentcode.probe").run_sync({
      { "server/info", vim.empty_dict() },
      { "agent/list", vim.empty_dict() },
      { "project/list", vim.empty_dict() },
      function(r)
        local caps = r.initialize and r.initialize.capabilities
        if type(caps) == "table" and caps.machines then
          return { "machine/list", vim.empty_dict() }
        end
        return nil
      end,
    }, 8000)
    info = results[1]
    agents = results[2] and results[2].agents
    projects = results[3] and results[3].projects
    machines = results[4] and results[4].machines
    local caps = results.initialize and results.initialize.capabilities
    if results.initialize then
      relays = type(caps) == "table" and caps.machines == true
    end
    if err and agents then
      -- Only the project or machine list failed (an older server): report
      -- the rest.
      if projects and relays then
        merr = err
      end
      err = nil
    end
  end
  if err and not info then
    h.warn("no server answers: " .. tostring(err.message), {
      "The first :AgentCode command starts one (the bridge starts a local server by itself).",
      "Or run `agentcode serve` yourself, or `agentcode service install` for a user service.",
    })
    return
  end
  if info then
    local s = info.server or {}
    local one_line = require("agentcode.text").one_line
    h.ok(
      one_line(
        string.format(
          "%s, version %s, protocol %s",
          tostring(s.name),
          tostring(s.version),
          tostring(info.protocol)
        )
      )
    )
    h.info(
      one_line("config: " .. tostring(info.config_dir) .. "  data: " .. tostring(info.data_dir))
    )
  end
  if err then
    h.warn("the agent list failed: " .. tostring(err.message))
    return
  end
  agents_report(h, agents or {})
  project_report(h, projects)
  if relays ~= nil then
    machines_report(h, relays, machines, merr)
  end
end

return M
