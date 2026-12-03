-- Managing sessions: rename, archive, delete, fork, and the picker that
-- offers these for any session (`:AgentCode sessions manage`).

local client = require("agentcode.client")
local pickers = require("agentcode.pickers")
local session_mod = require("agentcode.session")
local sessions = require("agentcode.sessions")

local M = {}

local function notify(msg, level)
  require("agentcode.text").notify(msg, level)
end

local function title_of(summary)
  return summary.title or summary.id
end

--- Renames a session. Asks for the title when none is given.
---@param id string
---@param title string|nil
---@param cb fun(err: table|nil)|nil
function M.rename(id, title, cb)
  cb = cb or function() end
  local function apply(text)
    if not text or vim.trim(text) == "" then
      return cb({ message = "no title" })
    end
    client.call("session/update", {
      session_id = id,
      title = vim.trim(text),
      idempotency_key = session_mod.idempotency_key(),
    }, function(err)
      if err then
        notify("could not rename: " .. tostring(err.message), vim.log.levels.ERROR)
      end
      cb(err)
    end)
  end
  if title then
    apply(title)
    return
  end
  local held = sessions.by_id[id]
  local current = held and held.state.session and held.state.session.title or ""
  -- The title is the server's: one line, control characters visible.
  vim.ui.input(
    { prompt = "agentcode: title ", default = require("agentcode.text").one_line(current) },
    apply
  )
end

--- Archives (or with `archived = false` unarchives) a session.
---@param id string
---@param archived boolean
---@param cb fun(err: table|nil)|nil
function M.archive(id, archived, cb)
  client.call("session/update", {
    session_id = id,
    archived = archived,
    idempotency_key = session_mod.idempotency_key(),
  }, function(err)
    if err then
      notify("could not archive: " .. tostring(err.message), vim.log.levels.ERROR)
    else
      notify((archived and "archived " or "unarchived ") .. id)
    end
    if cb then
      cb(err)
    end
  end)
end

--- Deletes a session after asking (unless `opts.force`). The session's
--- buffer and its worktree, if any, go with it.
---@param id string
---@param opts {force: boolean|nil, title: string|nil}|nil
---@param cb fun(err: table|nil)|nil
function M.delete(id, opts, cb)
  opts = opts or {}
  cb = cb or function() end
  local function go()
    client.call("session/delete", {
      session_id = id,
      idempotency_key = session_mod.idempotency_key(),
    }, function(err)
      if err then
        notify("could not delete: " .. tostring(err.message), vim.log.levels.ERROR)
        return cb(err)
      end
      local view = require("agentcode.ui.session").views[id]
      sessions.forget(id)
      if view then
        view:dispose()
        pcall(vim.api.nvim_buf_delete, view.buf, { force = true })
      end
      require("agentcode.feed").sessions[id] = nil
      notify("deleted " .. (opts.title or id))
      cb(nil)
    end)
  end
  if opts.force then
    go()
    return
  end
  pickers.confirm(
    "agentcode: delete " .. (opts.title or id) .. " and its worktree, if any?",
    function(yes)
      if yes then
        go()
      else
        cb({ message = "cancelled" })
      end
    end
  )
end

--- The turns a fork can start from, newest first: completed and not undone.
---@param session agentcode.Session
---@return table[]
function M.fork_points(session)
  local out = {}
  for i = #session.state.turns, 1, -1 do
    local turn = session.state.turns[i]
    if turn.status ~= "running" and not turn.rewound_at then
      out[#out + 1] = turn
    end
  end
  return out
end

--- Forks a session at a turn (the new session keeps that turn and everything
--- before it) and opens the new one. Without a turn it asks. Needs the
--- `fork` capability.
---@param session agentcode.Session
---@param turn table|nil
---@param cb fun(err: table|nil, forked: agentcode.Session|nil)|nil
function M.fork(session, turn, cb)
  cb = cb or function() end
  if not session:capabilities().fork then
    notify("this agent cannot fork a session", vim.log.levels.WARN)
    return cb({ message = "unsupported" })
  end
  local function go(t)
    client.call("session/fork", {
      session_id = session.id,
      turn_id = t and t.id or nil,
      idempotency_key = session_mod.idempotency_key(),
    }, function(err, result)
      if err or not (result and result.session) then
        notify("could not fork: " .. tostring(err and err.message), vim.log.levels.ERROR)
        return cb(err or { message = "no session" })
      end
      sessions.open(result.session.id, function(oerr, forked)
        if not oerr and forked then
          require("agentcode.ui.panel").open(forked)
        end
        cb(oerr, forked)
      end)
    end)
  end
  if turn then
    go(turn)
    return
  end
  local points = M.fork_points(session)
  if #points == 0 then
    notify("no completed turn to fork from", vim.log.levels.WARN)
    return cb({ message = "no turn" })
  end
  pickers.select(points, {
    prompt = "agentcode: fork after turn",
    format_item = function(t)
      return require("agentcode.ui.review").describe_turn(session, t)
    end,
  }, function(choice)
    if choice then
      go(choice)
    end
  end)
end

local ACTIONS = {
  { id = "open", label = "Open" },
  { id = "rename", label = "Rename…" },
  { id = "archive", label = "Archive" },
  { id = "unarchive", label = "Unarchive" },
  { id = "fork", label = "Fork from a turn…" },
  { id = "delete", label = "Delete…" },
}

--- Picks a session (archived ones included), then what to do with it.
function M.manage()
  sessions.pick(nil, {
    archived = true,
    prompt = "agentcode: manage session",
    summary = function(summary)
      local actions = {}
      for _, a in ipairs(ACTIONS) do
        local skip = (a.id == "archive" and summary.archived)
          or (a.id == "unarchive" and not summary.archived)
        if not skip then
          actions[#actions + 1] = a
        end
      end
      pickers.select(actions, {
        prompt = "agentcode: " .. title_of(summary),
        format_item = function(a)
          return a.label
        end,
      }, function(action)
        if not action then
          return
        end
        if action.id == "open" or action.id == "fork" then
          sessions.open(summary.id, function(err, s)
            if err or not s then
              return
            end
            if action.id == "open" then
              require("agentcode.ui.panel").open(s)
            else
              M.fork(s)
            end
          end)
        elseif action.id == "rename" then
          M.rename(summary.id)
        elseif action.id == "archive" or action.id == "unarchive" then
          M.archive(summary.id, action.id == "archive")
        elseif action.id == "delete" then
          M.delete(summary.id, { title = title_of(summary) })
        end
      end)
    end,
  })
end

return M
