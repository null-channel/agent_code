-- `:AgentCode push`, `:AgentCode pr` and `:AgentCode autopush` for the
-- current session (docs/machines-and-git.md, section 5): commit what the
-- session's working directory holds and push its branch, open a pull
-- request for it, or do the push by itself after every turn.
--
-- Each is offered where the session's computer can do it: its server says
-- `workspace.push` (and, for a pull request, `projects.github`: the `gh`
-- program is there). The server's message and `data.detail` are shown as
-- given. A failed automatic push (`workspace.pushed` with `error`) is shown
-- as a warning once; the session header shows the last push.

local client = require("agentcode.client")
local machines = require("agentcode.machines")

local M = {}

local function notify(msg, level)
  require("agentcode.text").notify(msg, level)
end

-- Pushing and opening a pull request take as long as `git` and `gh` do:
-- the server gives a push two minutes.
M.TIMEOUT_MS = 300000

--- Where the session runs, for messages: "this computer" or the machine.
---@param machine_id string|nil
---@return string
local function where(machine_id)
  return machine_id and machines.name(machine_id) or "this computer"
end

--- The server's error, as given: its message and `data.detail`.
---@param prefix string
---@param err table
---@return string
function M.error_text(prefix, err)
  local msg = prefix .. ": " .. tostring(err.message)
  local detail = type(err.data) == "table" and err.data.detail or nil
  if detail and detail ~= "" then
    msg = msg .. "\n" .. tostring(detail)
  end
  return msg
end

--- `cb(session, machine_id)` when the session's computer can do `what`
--- ("push" or "pr"); else says why and calls nothing.
---@param what "push"|"pr"
---@param cb fun(session: agentcode.Session, machine_id: string|nil)
function M.with_session(what, cb)
  local s = require("agentcode.sessions").current()
  if not s then
    notify("no session; start one with :AgentCode new or pick one with :AgentCode sessions")
    return
  end
  machines.resolve_session(s, function(mid)
    if mid and not machines.connected(mid) then
      notify(where(mid) .. " is not connected", vim.log.levels.WARN)
      return
    end
    local caps = machines.capabilities(mid)
    if not (type(caps.workspace) == "table" and caps.workspace.push) then
      notify(
        "the agentcode server on " .. where(mid) .. " cannot push (it is older)",
        vim.log.levels.WARN
      )
      return
    end
    if what == "pr" and not (type(caps.projects) == "table" and caps.projects.github) then
      notify(
        "pull requests need the `gh` program on "
          .. where(mid)
          .. ", and its server did not find it",
        vim.log.levels.WARN
      )
      return
    end
    cb(s, mid)
  end)
end

--- One line for a push's result.
---@param r table WorkspacePushResult
---@return string
function M.describe(r)
  local branch = tostring(r.branch or "?")
  local commit = type(r.commit) == "string" and r.commit:sub(1, 7) or nil
  if commit and r.pushed then
    return "committed " .. commit .. " and pushed " .. branch
  elseif r.pushed then
    return "pushed " .. branch
  elseif commit then
    return "committed " .. commit .. " on " .. branch .. "; the remote already had the rest"
  end
  return "nothing to push: " .. branch .. " is up to date with its remote"
end

--- `:AgentCode push [message]`.
---@param message string|nil the commit message (default: the session's title)
---@param cb fun(err: table|nil, result: table|nil)|nil
function M.push(message, cb)
  cb = cb or function() end
  M.with_session("push", function(s)
    client.call("workspace/push", {
      session_id = s.id,
      message = (message and message ~= "") and message or nil,
      idempotency_key = require("agentcode.session").idempotency_key(),
    }, function(err, result)
      if err then
        notify(M.error_text("push failed", err), vim.log.levels.ERROR)
        return cb(err, nil)
      end
      notify(M.describe(result or {}))
      cb(nil, result)
    end, { timeout_ms = M.TIMEOUT_MS })
  end)
end

--- `:AgentCode pr [title]`. The address goes to the register
--- `config.pr_register` (the unnamed register by default).
---@param title string|nil
---@param cb fun(err: table|nil, result: table|nil)|nil
function M.pull_request(title, cb)
  cb = cb or function() end
  M.with_session("pr", function(s)
    client.call("workspace/pull_request", {
      session_id = s.id,
      title = (title and title ~= "") and title or nil,
      idempotency_key = require("agentcode.session").idempotency_key(),
    }, function(err, result)
      if err then
        notify(M.error_text("pull request failed", err), vim.log.levels.ERROR)
        return cb(err, nil)
      end
      result = result or {}
      local url = tostring(result.url or "")
      local reg = require("agentcode.config").get().pr_register
      local text = require("agentcode.text")
      local put = ""
      if reg and reg ~= "" and url ~= "" and not text.has_control(url) then
        vim.fn.setreg(reg, url)
        put = " (in register " .. reg .. ")"
      end
      notify(
        (result.created and "opened a pull request: " or "a pull request is already open: ")
          .. url
          .. put
      )
      M.last_url = url
      cb(nil, result)
    end, { timeout_ms = M.TIMEOUT_MS })
  end)
end

--- `:AgentCode autopush [on|off]`: sets the session's `auto_push`, or says
--- what it is.
---@param arg string|nil
---@param cb fun(err: table|nil, result: table|nil)|nil
function M.autopush(arg, cb)
  cb = cb or function() end
  M.with_session("push", function(s)
    local cfg = s.state.session and s.state.session.config or {}
    if arg == nil or arg == "" then
      notify("automatic push after each turn is " .. (cfg.auto_push and "on" or "off"))
      return cb(nil, nil)
    end
    if arg ~= "on" and arg ~= "off" then
      notify("autopush: on or off", vim.log.levels.WARN)
      return cb({ message = "on or off" }, nil)
    end
    s:set_config("auto_push", arg == "on", function(err, result)
      if err then
        notify(M.error_text("could not set autopush", err), vim.log.levels.ERROR)
        return cb(err, nil)
      end
      notify("automatic push after each turn: " .. arg)
      cb(nil, result)
    end)
  end)
end

--- A live `workspace.pushed`: an automatic push that failed is a warning,
--- once; anything else is quiet (the header shows it, and a push asked for
--- here was already reported).
---@param session agentcode.Session
---@param data table
function M.on_pushed(session, data)
  if type(data) ~= "table" or not data.error or not data.automatic then
    return
  end
  local title = session.state.session and session.state.session.title
  notify(
    "automatic push" .. (title and (" of " .. title) or "") .. " failed: " .. tostring(data.error),
    vim.log.levels.WARN
  )
end

--- Shows a session's failed automatic pushes.
---@param session agentcode.Session
function M.attach(session)
  session:on("workspace.pushed", function(data)
    M.on_pushed(session, data)
  end)
end

return M
