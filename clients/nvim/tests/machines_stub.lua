-- Shared by machines_spec.lua and push_spec.lua: a stubbed server and
-- the computers, projects and sessions the tests use.

local client = require("agentcode.client")

local M = {}

function M.stub(answers)
  local calls = {}
  client.call = function(method, params, cb, opts)
    calls[#calls + 1] = { method = method, params = vim.deepcopy(params), opts = opts }
    local a = answers[method]
    local err, result
    if type(a) == "function" then
      err, result = a(params)
    else
      result = a
    end
    if cb then
      cb(err, result)
    end
  end
  return calls
end

function M.calls_to(calls, method)
  local out = {}
  for _, c in ipairs(calls) do
    if c.method == method then
      out[#out + 1] = c
    end
  end
  return out
end

M.FAR = {
  id = "mch_far",
  name = "far",
  status = "connected",
  target = { ssh = { host = "far.example" } },
  capabilities = { workspace = { push = true }, projects = { create = true } },
}

function M.relaying(caps)
  client.server_info = {
    capabilities = vim.tbl_deep_extend(
      "force",
      { machines = true, workspace = { push = true } },
      caps or {}
    ),
  }
end

function M.with_far(extra)
  local m = vim.tbl_deep_extend("force", M.FAR, extra or {})
  require("agentcode.machines").list = { m }
  require("agentcode.machines").loaded = true
  return m
end

M.HERE = {
  id = "prj_here",
  name = "app",
  root = "/nowhere/app",
  remote = { url = "git@github.com:me/app.git", key = "github.com/me/app" },
}
M.THERE = {
  id = "prj_there",
  name = "app",
  root = "/nowhere/app",
  machine_id = "mch_far",
  remote = { url = "git@github.com:me/app.git", key = "github.com/me/app" },
}

function M.cwd_is(project)
  local projects = require("agentcode.projects")
  local p = vim.tbl_extend("force", project, { root = projects.normalize(vim.fn.getcwd()) })
  projects.cache[projects.normalize(vim.fn.getcwd())] = p
  projects.remember({ p })
  return p
end

function M.current_session(project_id, extra)
  local sessions = require("agentcode.sessions")
  local s = require("agentcode.session").new("ses_cur")
  s.state.session = vim.tbl_extend("force", {
    id = "ses_cur",
    project_id = project_id,
    agent_id = "mock",
    title = "Fix it",
    status = "idle",
    config = {},
  }, extra or {})
  sessions.by_id[s.id] = s
  sessions.set_current(s)
  return s
end

return M
