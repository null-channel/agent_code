-- Trusting a project: whether the server loads the project's own
-- configuration (`.agentcode/config.toml` and `.agentcode/agents/*.md`).
--
-- This module keeps what the plugin knows about each project's trust (from
-- `project/list`, `project/trust` and the `project.changed` events of the
-- server feed), and with it:
--
--   - the once-per-session notice when the panel opens in a project that has
--     its own configuration and is not trusted, and the quiet marker in the
--     panel header while that is so (it never asks anything by itself);
--   - a single notice when the current project stops being trusted
--     elsewhere (another client, the command line, the server), saying
--     why from the event's reason: revoked, or withdrawn by the server
--     after a turn changed the project's configuration or was cut off;
--   - messages for the errors trust causes, which say what happened and
--     what to do.
--
-- The commands that show the preview and change trust are in
-- agentcode.trust.commands.

local client = require("agentcode.client")

local M = {}

-- JSON-RPC error codes (crates/ac-protocol/src/error.rs).
M.FORBIDDEN = -32002
M.CONFLICT = -32004
M.INVALID_STATE = -32007

M.by_id = {} ---@type table<string, table> the latest Project by id
M.noticed = {} ---@type table<string, boolean> project ids told about, this Neovim session
M.expect = {} ---@type table<string, boolean> trust values this editor itself is setting

local function notify(msg, level)
  require("agentcode.text").notify(msg, level)
end

local function redraw()
  local ok, session_ui = pcall(require, "agentcode.ui.session")
  if ok then
    for _, view in pairs(session_ui.views) do
      view:schedule()
    end
  end
  local okp, panel = pcall(require, "agentcode.ui.panel")
  if okp and panel.refresh_placeholder then
    panel.refresh_placeholder()
  end
end

--- True when the project has its own configuration that is not loaded.
---@param p table|nil a Project
---@return boolean
function M.untrusted_config(p)
  return type(p) == "table" and p.local_config == true and p.trusted ~= true
end

--- Records projects as the server describes them, and keeps the project
--- cache (agentcode.projects) up to date. Starts the server feed when one
--- of them has its own configuration, so a change of its trust is seen.
---@param list table[]
function M.remember(list)
  local feed_needed = false
  for _, p in ipairs(list or {}) do
    if type(p) == "table" and p.id then
      M.by_id[p.id] = p
      for _, cached in pairs(require("agentcode.projects").cache) do
        if type(cached) == "table" and cached.id == p.id and cached ~= p then
          cached.trusted = p.trusted
          cached.local_config = p.local_config
          cached.name = p.name
        end
      end
      feed_needed = feed_needed or p.local_config == true
    end
  end
  if feed_needed then
    require("agentcode.feed").start()
  end
end

--- The project of the current working directory, if the plugin knows it
--- already (no request).
---@return table|nil
function M.cwd_project()
  local projects = require("agentcode.projects")
  local p = projects.cache[projects.normalize(vim.fn.getcwd())]
  if p and p.id and M.by_id[p.id] then
    return M.by_id[p.id]
  end
  return p
end

--- The text of the panel header's marker for a project, or nil when there
--- is nothing to say.
---@param project_id string|nil
---@return string|nil
function M.marker(project_id)
  local p = project_id and M.by_id[project_id]
  if not p then
    local cwd = M.cwd_project()
    p = cwd and (not project_id or cwd.id == project_id) and cwd or nil
  end
  if M.untrusted_config(p) then
    return "project config not trusted (:AgentCode project)"
  end
  return nil
end

--- Says once per Neovim session that `p` has its own configuration and is
--- not trusted. Non-blocking; asks nothing.
---@param p table|nil
function M.notice(p)
  if not M.untrusted_config(p) or M.noticed[p.id] then
    return
  end
  M.noticed[p.id] = true
  notify(
    "project "
      .. tostring(p.name)
      .. " has its own configuration (.agentcode/), not loaded because it is not trusted; :AgentCode project shows what it contains"
  )
end

--- Called when the panel opens: the notice, from what is known already, or
--- from a `project/list` when connected and the project is not cached. The
--- project is never added to the server for this.
function M.on_panel_open()
  local p = M.cwd_project()
  if p then
    M.notice(M.by_id[p.id] or p)
    return
  end
  if client.state ~= "ready" or client.dropped then
    return
  end
  local projects = require("agentcode.projects")
  local dir = projects.normalize(vim.fn.getcwd())
  client.call("project/list", nil, function(err, result)
    if err then
      return
    end
    local list = (result and result.projects) or {}
    M.remember(list)
    local found = projects.find(list, dir)
    if found then
      M.notice(found)
      redraw()
    end
  end)
end

--- True when `id` is a project this editor works in: the working
--- directory's, or that of a session it holds.
local function current_project(id)
  local cwd = M.cwd_project()
  if cwd and cwd.id == id then
    return true
  end
  for _, s in pairs(require("agentcode.sessions").by_id) do
    if s.state.session and s.state.session.project_id == id then
      return true
    end
  end
  return false
end

-- Why trust went, by the `reason` of `project.changed`. Anything else (an
-- unknown reason, or none from an older server) is an ordinary revocation.
local WHY = {
  suspended = "the server withdrew trust because a turn changed the project's own configuration (.agentcode/), so its .agentcode/ files are not loaded. Look at what changed first (:AgentCode project shows the configuration as it is now), then :AgentCode trust trusts it again",
  suspended_unchecked = "the server withdrew trust because a turn was cut off (the server or its session stopped) before it could check whether the turn changed the project's own configuration (.agentcode/), so its .agentcode/ files are not loaded. Look at the configuration first (:AgentCode project shows it), then :AgentCode trust trusts it again",
}

--- The message for the current project's trust going, from the event's
--- `reason`.
---@param p table the Project
---@param reason any
---@return string
function M.withdrawn_message(p, reason)
  local why = type(reason) == "string" and WHY[reason]
  if why then
    return "project "
      .. tostring(p.name)
      .. " is no longer trusted: "
      .. why
      .. ". Until then sessions on its own agents cannot start another turn"
  end
  return "project "
    .. tostring(p.name)
    .. " is no longer trusted: trust was revoked outside this editor, so its .agentcode/ files are not loaded, and sessions on its own agents cannot start another turn. :AgentCode project shows its configuration; :AgentCode trust trusts it again"
end

--- Applies a `project.changed` event.
---@param ev table
function M.on_event(ev)
  if type(ev) ~= "table" or ev.type ~= "project.changed" then
    return
  end
  local d = type(ev.data) == "table" and ev.data or {}
  local p = d.project
  if type(p) ~= "table" or not p.id then
    return
  end
  local before = M.by_id[p.id]
  -- Read before remember() updates the cached tables in place.
  local was = before ~= nil and before.trusted == true
  if d.removed then
    M.by_id[p.id] = nil
    redraw()
    return
  end
  M.remember({ p })
  local now = p.trusted == true
  local mine = M.expect[p.id]
  if mine ~= nil and mine == now then
    -- This editor's own :AgentCode trust or untrust; it says so itself.
    M.expect[p.id] = nil
  elseif was and not now and current_project(p.id) then
    notify(M.withdrawn_message(p, d.reason), vim.log.levels.WARN)
    -- The panel notice need not repeat it.
    M.noticed[p.id] = true
  end
  redraw()
end

client.on("event", function(ev)
  M.on_event(ev)
end)

-- ---------------------------------------------------------------------------
-- Errors

--- How to trust from this editor, for messages.
M.HOW = ":AgentCode project shows what it would load, :AgentCode trust trusts it"

--- The message for a `project/trust` that the server refused.
---@param err table
---@param project table|nil
---@param trusting boolean
---@return string
function M.trust_error(err, project, trusting)
  local name = project and project.name or "the project"
  if err.code == M.FORBIDDEN then
    return string.format(
      "%s %s needs the admin scope, and this connection does not have it (a remote server with a limited token). Run `agentcode projects %s %s` on the server's machine, or connect with a token that has the admin scope",
      trusting and "trusting" or "withdrawing trust in",
      tostring(name),
      trusting and "trust" or "untrust",
      -- Quoted as a shell needs it, so a root with spaces stays one path.
      -- Raw: the notification makes the whole message visible once.
      require("agentcode.trust.preview").quote(project and project.root or ".")
    )
  end
  return "could not change the trust of " .. tostring(name) .. ": " .. tostring(err.message)
end

--- Looks up whether `agent_id` is one only the untrusted project's files
--- define, and calls `cb(message|nil)` with the message for it.
local function project_agent_message(project_id, agent_id, make, cb)
  if not (project_id and agent_id) then
    return cb(nil)
  end
  client.call("project/list", nil, function(lerr, list)
    if lerr then
      return cb(nil)
    end
    M.remember((list and list.projects) or {})
    local p = M.by_id[project_id]
    if not p or p.trusted then
      return cb(nil)
    end
    client.call("project/config", { project_id = project_id }, function(cerr, cfg)
      if cerr then
        return cb(nil)
      end
      for _, a in ipairs((cfg and cfg.agents) or {}) do
        if a.id == agent_id then
          return cb(make(p))
        end
      end
      cb(nil)
    end)
  end)
end

--- For a `session/create` refused because the agent comes from an
--- untrusted project's files: `cb(message)` with what happened and what to
--- do, or `cb(nil)` when the error is about something else.
---@param err table|nil
---@param project_id string|nil
---@param agent_id string|nil
---@param cb fun(message: string|nil)
function M.explain_create(err, project_id, agent_id, cb)
  if not err or err.code ~= M.INVALID_STATE then
    return cb(nil)
  end
  project_agent_message(project_id, agent_id, function(p)
    return string.format(
      "agent `%s` comes from project %s's own configuration (.agentcode/), which is not loaded because the project is not trusted. %s; or start the session on another agent",
      tostring(agent_id),
      tostring(p.name),
      M.HOW
    )
  end, cb)
end

--- For a turn refused because the session's agent comes from a project
--- that is no longer trusted: `cb(message)`, or `cb(nil)`.
---@param err table|nil
---@param session table an agentcode.Session
---@param cb fun(message: string|nil)
function M.explain_turn(err, session, cb)
  local info = session and session.state and session.state.session
  if not err or err.code ~= M.INVALID_STATE or not info then
    return cb(nil)
  end
  project_agent_message(info.project_id, info.agent_id, function(p)
    return string.format(
      "this session runs on agent `%s` from project %s's own configuration, and the project is no longer trusted, so it cannot start another turn. %s again; or start a new session on another agent with :AgentCode new",
      tostring(info.agent_id),
      tostring(p.name),
      M.HOW
    )
  end, cb)
end

--- For tests.
function M._reset()
  require("agentcode.trust.commands").seen = { cfg = nil, to_end = false }
  M.by_id = {}
  M.noticed = {}
  M.expect = {}
end

return M
