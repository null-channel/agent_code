-- `:AgentCode new on=<computer>`: a session on another computer, in the
-- repository's checkout there (docs/machines-and-git.md, section 2).
--
-- The repository is the one of the project the session would use here (the
-- working directory's). Its checkout on that computer is the project there
-- with the same `remote.key`; when there is none, `project/create {url,
-- machine_id}` clones it first (the call has no time limit, and the editor
-- is not blocked meanwhile). A project without a remote runs only where
-- its directory is.

local client = require("agentcode.client")
local machines = require("agentcode.machines")
local projects = require("agentcode.projects")

local M = {}

local function notify(msg, level)
  require("agentcode.text").notify(msg, level)
end

local one_line = function(s)
  return require("agentcode.text").one_line(tostring(s))
end

--- Splits `new` arguments into the agent and the computer (`on=<name>`).
---@param args string[]
---@return string|nil agent, string|nil on
function M.parse(args)
  local agent, on
  for _, a in ipairs(args or {}) do
    local v = a:match("^on=(.*)$")
    if v then
      on = v
    elseif not agent then
      agent = a
    end
  end
  return agent, on
end

--- What `on=` completes to: the connected computers, by name (by id when
--- the name holds white space, which a command line splits).
---@return string[]
function M.candidates()
  if not machines.loaded and client.state == "ready" then
    machines.refresh()
  end
  local out = {}
  for _, m in ipairs(machines.connected_list()) do
    local word = m.name
    if type(word) ~= "string" or word == "" or word:find("%s") then
      word = m.id
    end
    out[#out + 1] = "on=" .. word
  end
  return out
end

--- The checkout among `list` of the repository `key` on machine `id`.
---@param list table[]
---@param id string
---@param key string
---@return table|nil
function M.checkout(list, id, key)
  for _, p in ipairs(list or {}) do
    if
      p.machine_id == id
      and type(p.remote) == "table"
      and p.remote.key == key
      and not p.archived
    then
      return p
    end
  end
  return nil
end

--- Creates a session on the computer `opts.on` names and opens it.
---@param opts {agent: string|nil, title: string|nil, on: string}
---@param cb fun(err: table|nil, session: agentcode.Session|nil)
function M.create(opts, cb)
  local sessions = require("agentcode.sessions")
  local function fail(msg, level)
    notify(msg, level or vim.log.levels.WARN)
    cb({ message = msg }, nil)
  end
  machines.ready(function()
    if not machines.enabled() then
      return fail("this server does not relay other computers, so on= cannot be used")
    end
    local m = machines.find(opts.on)
    if not m then
      local names = {}
      for _, x in ipairs(machines.connected_list()) do
        names[#names + 1] = one_line(x.name)
      end
      return fail(
        "no computer named "
          .. one_line(opts.on)
          .. (
            #names > 0 and ("; connected: " .. table.concat(names, ", ")) or "; none is connected"
          )
      )
    end
    local name = machines.name(m.id)
    if m.status ~= "connected" then
      return fail(name .. " is not connected")
    end
    projects.ensure(nil, function(perr, here)
      if perr or not here then
        return fail(
          "no project for " .. vim.fn.getcwd() .. ": " .. tostring(perr and perr.message),
          vim.log.levels.ERROR
        )
      end
      local remote = type(here.remote) == "table" and here.remote or nil
      if not (remote and remote.key and remote.url) then
        return fail(
          one_line(here.name or here.root)
            .. " has no remote (no `origin`), so it runs only on this computer, not on "
            .. name
        )
      end
      projects.list_all(function(lerr, list)
        if lerr then
          return fail("could not list projects: " .. tostring(lerr.message), vim.log.levels.ERROR)
        end
        local there = M.checkout(list, m.id, remote.key)
        if there then
          sessions.resolve_agent(opts.agent, function(agent)
            sessions.create_in(there, agent, opts, cb)
          end, there.id)
          return
        end
        local caps = machines.capabilities(m.id)
        if not (type(caps.projects) == "table" and caps.projects.create) then
          return fail(
            name
              .. " has no checkout of "
              .. one_line(remote.url)
              .. " and its server cannot clone one"
          )
        end
        -- The agents offered are that computer's, before the clone.
        sessions.resolve_agent(opts.agent, function(agent)
          notify("cloning " .. one_line(remote.url) .. " on " .. name .. "…")
          client.call("project/create", {
            url = remote.url,
            machine_id = m.id,
            idempotency_key = require("agentcode.session").idempotency_key(),
          }, function(cerr, result)
            local project = result and result.project
            if cerr or type(project) ~= "table" then
              local msg = "could not clone " .. one_line(remote.url) .. " on " .. name
              if cerr then
                msg = msg .. ": " .. tostring(cerr.message)
                local detail = type(cerr.data) == "table" and cerr.data.detail
                if detail then
                  msg = msg .. "\n" .. tostring(detail)
                end
              end
              notify(msg, vim.log.levels.ERROR)
              return cb(cerr or { message = msg }, nil)
            end
            project.machine_id = project.machine_id or m.id
            projects.remember({ project })
            sessions.create_in(project, agent, opts, cb)
          end, { timeout_ms = 0 })
        end, nil, m.id)
      end)
    end)
  end)
end

return M
