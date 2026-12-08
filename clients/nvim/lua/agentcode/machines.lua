-- Other computers ("machines") the server relays (docs/machines-and-git.md):
-- their list, kept current by `machine.changed` on the server feed, and
-- which computer a project or a session is on.
--
-- When the handshake says `capabilities.machines`, the list is asked for
-- once per connection. With machines, the server feed is started (for
-- `machine.changed`) and the projects are listed, so a session's computer
-- is known; with none, nothing else happens. A failing `machine/list` means
-- no machines. This server's own computer is not a machine: a project or a
-- session without a `machine_id` is here.

local client = require("agentcode.client")

local M = {}

-- The error a call gets when the machine it is for is not connected.
M.UNAVAILABLE = -32008

M.list = {} ---@type table[] Machine, in machine/list order
M.loaded = false
M.loading = nil ---@type fun()[]|nil callbacks waiting for the list in flight
M.listeners = {} ---@type fun(machine: table, relisted: boolean)[]

--- True when the server says it relays other computers.
---@return boolean
function M.enabled()
  local info = client.server_info
  return type(info) == "table"
    and type(info.capabilities) == "table"
    and info.capabilities.machines == true
end

--- True when the server relays at least one computer.
---@return boolean
function M.any()
  return #M.list > 0
end

---@param id string|nil
---@return table|nil
function M.get(id)
  if not id then
    return nil
  end
  for _, m in ipairs(M.list) do
    if m.id == id then
      return m
    end
  end
  return nil
end

--- The machine a word names: its id, its name, or its name in any case.
---@param word string|nil
---@return table|nil
function M.find(word)
  if not word or word == "" then
    return nil
  end
  for _, m in ipairs(M.list) do
    if m.id == word or m.name == word then
      return m
    end
  end
  local lower = word:lower()
  for _, m in ipairs(M.list) do
    if type(m.name) == "string" and m.name:lower() == lower then
      return m
    end
  end
  return nil
end

--- A machine's display name, on one line; its id when it is not known.
---@param id string|nil
---@return string
function M.name(id)
  local m = M.get(id)
  local name = m and m.name or id or "the other computer"
  return require("agentcode.text").one_line(tostring(name))
end

--- True when calls for the machine reach it now. This computer (nil)
--- always.
---@param id string|nil
---@return boolean
function M.connected(id)
  if id == nil then
    return true
  end
  local m = M.get(id)
  return m ~= nil and m.status == "connected"
end

--- The connected machines, in list order.
---@return table[]
function M.connected_list()
  local out = {}
  for _, m in ipairs(M.list) do
    if m.status == "connected" then
      out[#out + 1] = m
    end
  end
  return out
end

--- "<name> is not connected", for an `unavailable` error.
---@param err table
---@return string
function M.not_connected(err)
  local id = type(err.data) == "table" and err.data.machine_id or nil
  if id and not M.get(id) and M.enabled() then
    -- A machine this editor has not heard of yet: list them again.
    M.refresh()
  end
  return M.name(id) .. " is not connected"
end

--- True for an `unavailable` error.
---@param err table|nil
---@return boolean
function M.is_unavailable(err)
  return type(err) == "table" and err.code == M.UNAVAILABLE
end

-- ---------------------------------------------------------------------------
-- Where a project or a session is

--- The machine a project is on: nil for this computer. `known` is false
--- when the project is not held (then nothing says it is elsewhere).
---@param project_id string|nil
---@return string|nil machine_id, boolean known
function M.of_project(project_id)
  local p = project_id and require("agentcode.projects").by_id[project_id]
  if not p then
    return nil, false
  end
  return p.machine_id, true
end

--- The machine a session is on (a held session, or a SessionSummary): nil
--- for this computer. `known` is false when its project is not held while
--- the server relays machines, so it may be elsewhere.
---@param s table|nil
---@return string|nil machine_id, boolean known
function M.of_session(s)
  if type(s) ~= "table" then
    return nil, true
  end
  local project_id = s.project_id
  if not project_id and type(s.state) == "table" and type(s.state.session) == "table" then
    project_id = s.state.session.project_id
  end
  local id, known = M.of_project(project_id)
  if not known and not M.any() then
    -- No machines: every session is here.
    return nil, true
  end
  return id, known
end

--- `cb(machine_id)` with the machine a session is on, listing the projects
--- first when its project is not held. Nil is this computer.
---@param s table
---@param cb fun(machine_id: string|nil)
function M.resolve_session(s, cb)
  local id, known = M.of_session(s)
  if known then
    cb(id)
    return
  end
  require("agentcode.projects").list_all(function()
    cb((M.of_session(s)))
  end)
end

--- The capabilities of the server a session's calls reach: this server's,
--- or its machine's (from its last handshake; empty when not known).
---@param machine_id string|nil
---@return table
function M.capabilities(machine_id)
  if machine_id == nil then
    local info = client.server_info
    return type(info) == "table" and type(info.capabilities) == "table" and info.capabilities or {}
  end
  local m = M.get(machine_id)
  return m and type(m.capabilities) == "table" and m.capabilities or {}
end

-- ---------------------------------------------------------------------------
-- Keeping the list

local function emit(machine, relisted)
  for _, fn in ipairs(M.listeners) do
    pcall(fn, machine, relisted)
  end
end

--- Asks for the list again (`machine/list`); `cb()` when it is in. With
--- machines it starts the server feed and lists the projects.
---@param cb fun()|nil
function M.refresh(cb)
  if not M.enabled() then
    M.list = {}
    M.loaded = true
    if cb then
      cb()
    end
    return
  end
  if M.loading then
    if cb then
      table.insert(M.loading, cb)
    end
    return
  end
  M.loading = { cb }
  client.call("machine/list", nil, function(err, result)
    local waiting = M.loading or {}
    M.loading = nil
    if err or type(result) ~= "table" or type(result.machines) ~= "table" then
      -- An older server, or a failure: no machines, never a broken start.
      M.list = {}
    else
      M.list = result.machines
    end
    M.loaded = true
    local function done()
      for _, fn in ipairs(waiting) do
        pcall(fn)
      end
      pcall(vim.cmd.redrawstatus)
    end
    if #M.list == 0 then
      return done()
    end
    -- `machine.changed` comes on the server feed (which, started here, does
    -- not ask for this list again).
    M.starting_feed = true
    require("agentcode.feed").start(function()
      M.starting_feed = false
    end)
    require("agentcode.projects").list_all(function()
      done()
    end)
  end)
end

--- `cb()` once the list is known on this connection.
---@param cb fun()
function M.ready(cb)
  if M.loaded and not M.loading then
    cb()
    return
  end
  M.refresh(cb)
end

--- Lists projects and sessions again after a machine connected, was lost
--- or was removed, then calls the listeners.
---@param machine table
local function relist(machine)
  require("agentcode.projects").list_all(function()
    local feed = require("agentcode.feed")
    local function done()
      emit(machine, true)
    end
    if not feed.active then
      return done()
    end
    feed.relist(function()
      done()
    end)
  end)
end

--- Applies a `machine.changed` event.
---@param data table
function M.on_changed(data)
  local m = type(data) == "table" and data.machine or nil
  if type(m) ~= "table" or not m.id then
    return
  end
  local held = M.get(m.id)
  local was = held and held.status == "connected"
  if data.removed then
    for i, x in ipairs(M.list) do
      if x.id == m.id then
        table.remove(M.list, i)
        break
      end
    end
  elseif held then
    for i, x in ipairs(M.list) do
      if x.id == m.id then
        M.list[i] = m
      end
    end
  else
    M.list[#M.list + 1] = m
  end
  M.loaded = true
  local is = not data.removed and m.status == "connected"
  pcall(vim.cmd.redrawstatus)
  if data.removed or was ~= is then
    relist(m)
  else
    emit(m, false)
  end
end

client.on("event", function(ev)
  if type(ev) ~= "table" then
    return
  end
  if ev.type == "machine.changed" then
    M.on_changed(ev.data)
  elseif ev.type == "project.changed" and type(ev.data) == "table" then
    local p = ev.data.project
    if type(p) == "table" and p.id then
      require("agentcode.projects").remember({ p }, ev.data.removed == true)
    end
  end
end)

client.on("ready", function()
  M.loaded = false
  if M.enabled() then
    M.refresh()
  else
    M.list = {}
    M.loaded = true
  end
end)

--- For tests.
function M._reset()
  M.list = {}
  M.loaded = false
  M.loading = nil
  M.starting_feed = false
end

return M
