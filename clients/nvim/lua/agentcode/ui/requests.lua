-- Approvals and questions: buffer-local keys in the session buffer (bound
-- only for the options open requests actually offer), the interactive answer
-- through vim.ui.select and vim.ui.input (`:AgentCode respond`, from any
-- window), declining, and a notification when a request opens while its
-- session is not on screen.

local config = require("agentcode.config")
local render = require("agentcode.ui.render")

local M = {}

local OPTION_KINDS = { "allow_once", "allow_session", "allow_always", "deny", "deny_always" }

local function notify(msg, level)
  vim.notify("agentcode: " .. msg, level or vim.log.levels.INFO)
end

--- The open request to act on in a view: the one under the cursor when the
--- cursor is in the session window, else the oldest open one.
---@param view agentcode.View|nil
---@param session agentcode.Session
---@return table|nil
function M.target(view, session)
  local st = session.state
  if view and vim.api.nvim_get_current_buf() == view.buf then
    local row = vim.api.nvim_win_get_cursor(0)[1] - 1
    local b = view:block_at(row)
    if b and b.key:sub(1, 4) == "req:" then
      local r = st:request(b.key:sub(5))
      if r and r.status == "open" then
        return r
      end
    end
  end
  return st:open_requests()[1]
end

--- Declines a request: a permission is denied, a question gets no answer.
---@param session agentcode.Session
---@param request table
---@param cb function|nil
function M.decline(session, request, cb)
  session:respond(request.id, { type = "declined" }, cb)
end

--- Answers a permission request with the option of the given kind.
---@param session agentcode.Session
---@param request table
---@param kind string
---@param cb function|nil
---@return boolean false when the request offers no such option
function M.answer_kind(session, request, kind, cb)
  for _, o in ipairs((request.permission or {}).options or {}) do
    if o.kind == kind then
      session:respond(request.id, { type = "option", option_id = o.id }, cb)
      return true
    end
  end
  notify("this request does not offer " .. kind:gsub("_", " "), vim.log.levels.WARN)
  return false
end

local DECLINE = "Dismiss (decline)"

--- Asks for a permission answer with vim.ui.select.
local function choose_permission(session, request, cb)
  local options = (request.permission or {}).options or {}
  local items = {}
  for _, o in ipairs(options) do
    items[#items + 1] = o
  end
  items[#items + 1] = { id = false, label = DECLINE }
  vim.ui.select(items, {
    prompt = "agentcode: " .. tostring((request.permission or {}).title or "Permission"),
    format_item = function(o)
      return o.label
    end,
  }, function(choice)
    if not choice then
      return
    end
    if choice.id == false then
      M.decline(session, request, cb)
    else
      session:respond(request.id, { type = "option", option_id = choice.id }, cb)
    end
  end)
end

local function ask_text(q, prompt, done)
  if q.secret then
    -- vim.ui.input cannot hide what is typed; inputsecret can.
    vim.schedule(function()
      local ok, text = pcall(vim.fn.inputsecret, prompt)
      done(ok and text or nil)
    end)
    return
  end
  vim.ui.input({ prompt = prompt }, done)
end

local OTHER = { id = "\0other", label = "Other…" }
local DONE = { id = "\0done", label = "Done" }
local DECLINE_ITEM = { id = "\0decline", label = DECLINE }

--- Collects the answer to one question; `done(answer|nil, declined)`.
local function ask_question(q, index, total, done)
  local title = (q.header and (q.header .. ": ") or "") .. tostring(q.text or "")
  local prompt = string.format("agentcode (%d/%d): %s ", index, total, title)
  if not q.options or #q.options == 0 then
    ask_text(q, prompt, function(text)
      if text == nil then
        done(nil)
      else
        done({ option_ids = {}, text = text })
      end
    end)
    return
  end
  local chosen = {}
  local function pick()
    local items = {}
    for _, o in ipairs(q.options) do
      if not chosen[o.id] then
        items[#items + 1] = o
      end
    end
    if q.allow_other then
      items[#items + 1] = OTHER
    end
    if q.multi and next(chosen) then
      items[#items + 1] = DONE
    end
    items[#items + 1] = DECLINE_ITEM
    vim.ui.select(items, {
      prompt = prompt,
      format_item = function(o)
        local label = o.label
        if o.description then
          label = label .. " — " .. o.description
        end
        return label
      end,
    }, function(choice)
      if not choice then
        done(nil)
        return
      end
      local ids = {}
      for _, o in ipairs(q.options) do
        if chosen[o.id] then
          ids[#ids + 1] = o.id
        end
      end
      if choice == DECLINE_ITEM then
        done(nil, true)
      elseif choice == DONE then
        done({ option_ids = ids })
      elseif choice == OTHER then
        ask_text(q, prompt, function(text)
          if text == nil then
            done(nil)
          else
            done({ option_ids = ids, text = text })
          end
        end)
      elseif q.multi then
        chosen[choice.id] = true
        pick()
      else
        done({ option_ids = { choice.id } })
      end
    end)
  end
  pick()
end

--- Asks each question of a question request in turn, then answers it.
--- Cancelling leaves the request open; "Dismiss" declines it.
local function answer_questions(session, request, cb)
  local qs = (request.question or {}).questions or {}
  local answers = vim.empty_dict()
  local i = 0
  local function next_question()
    i = i + 1
    local q = qs[i]
    if not q then
      session:respond(request.id, { type = "answers", answers = answers }, cb)
      return
    end
    ask_question(q, i, #qs, function(answer, declined)
      if declined then
        M.decline(session, request, cb)
      elseif answer == nil then
        notify("the question is still open; answer it with :AgentCode respond")
      else
        answers[q.id] = answer
        next_question()
      end
    end)
  end
  next_question()
end

--- Answers a request interactively.
---@param session agentcode.Session
---@param request table|nil the request; the target in the session's view when nil
---@param cb function|nil
function M.respond(session, request, cb)
  if not request then
    local view = require("agentcode.ui.session").views[session.id]
    request = M.target(view, session)
  end
  if not request then
    notify("no open request")
    return
  end
  if request.kind == "permission" then
    choose_permission(session, request, cb)
  elseif request.kind == "question" then
    answer_questions(session, request, cb)
  else
    vim.ui.select({ DECLINE_ITEM }, {
      prompt = "agentcode: a " .. tostring(request.kind) .. " request this version cannot answer",
      format_item = function(o)
        return o.label
      end,
    }, function(choice)
      if choice then
        M.decline(session, request, cb)
      end
    end)
  end
end

-- ---------------------------------------------------------------------------
-- Buffer-local keys

local function set_key(view, name, lhs, fn, desc)
  view.request_keys = view.request_keys or {}
  if view.request_keys[name] == lhs then
    return
  end
  vim.keymap.set("n", lhs, fn, { buffer = view.buf, nowait = true, silent = true, desc = desc })
  view.request_keys[name] = lhs
end

local function del_key(view, name)
  local lhs = view.request_keys and view.request_keys[name]
  if lhs then
    pcall(vim.keymap.del, "n", lhs, { buffer = view.buf })
    view.request_keys[name] = nil
  end
end

--- Binds the keys the open requests need, and unbinds the rest.
---@param view agentcode.View
function M.update_keys(view)
  local keys = config.get().keys
  local session = view.session
  local open = session.state:open_requests()
  local offered = {}
  for _, r in ipairs(open) do
    if r.kind == "permission" then
      for _, o in ipairs((r.permission or {}).options or {}) do
        if o.kind then
          offered[o.kind] = true
        end
      end
    end
  end
  for _, kind in ipairs(OPTION_KINDS) do
    local lhs = keys[kind]
    if lhs and offered[kind] then
      set_key(view, kind, lhs, function()
        local r = M.target(view, session)
        if r and r.kind == "permission" then
          M.answer_kind(session, r, kind)
        elseif r then
          notify("the open request is not a permission request")
        end
      end, "agentcode: " .. kind:gsub("_", " "))
    else
      del_key(view, kind)
    end
  end
  if #open > 0 and keys.respond then
    set_key(view, "respond", keys.respond, function()
      M.respond(session, M.target(view, session))
    end, "agentcode: answer the request")
  else
    del_key(view, "respond")
  end
  if #open > 0 and keys.decline then
    set_key(view, "decline", keys.decline, function()
      local r = M.target(view, session)
      if r then
        M.decline(session, r)
      end
    end, "agentcode: dismiss the request")
  else
    del_key(view, "decline")
  end
end

--- Tells the user about a request whose session is not on screen.
---@param view agentcode.View
---@param request table
function M.on_request_opened(view, request)
  if view:is_visible() then
    return
  end
  local what
  if request.kind == "permission" then
    what = "asks permission: " .. tostring((request.permission or {}).title or "")
  elseif request.kind == "question" then
    local q = ((request.question or {}).questions or {})[1]
    what = "has a question" .. (q and (": " .. tostring(q.text)) or "")
  else
    what = "needs an answer"
  end
  local title = view.session.state.session and view.session.state.session.title
  notify(
    string.format("%s %s (:AgentCode respond)", title or view.session.id, what),
    vim.log.levels.WARN
  )
end

-- Keep the render module's key names and these in one place.
M.option_key = render.option_key

return M
