-- Approvals and questions: buffer-local keys in the session buffer (bound
-- only for the options open requests actually offer), the interactive answer
-- through the picker and vim.ui.input (`:AgentCode respond`, from any
-- window), declining, and a notification when a request opens while its
-- session is not on screen.
--
-- The request's text is the server's: prompts and choices hold it on one
-- line with control characters visible (agentcode.text.one_line), so a
-- newline in a title cannot fake a list of choices, and while a permission
-- is answered the whole request (agentcode.ui.card) is shown in a preview
-- window, so what will run is seen in full, not as its first line.

local card = require("agentcode.ui.card")
local config = require("agentcode.config")
local pickers = require("agentcode.pickers")
local preview = require("agentcode.ui.preview")
local render = require("agentcode.ui.render")
local text = require("agentcode.text")

local M = {}

local OPTION_KINDS = { "allow_once", "allow_session", "allow_always", "deny", "deny_always" }

local function notify(msg, level)
  require("agentcode.text").notify(msg, level)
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

local function permission_answer(session, request, option, cb)
  local answer = { type = "option", option_id = option.id }
  if option.id ~= "access.temporary" or option.kind ~= "allow_session" then
    session:respond(request.id, answer, cb)
    return
  end
  pickers.select({ "This session", "Timed access" }, {
    prompt = "Temporary access",
  }, function(scope)
    if scope == "This session" then
      session:respond(request.id, answer, cb)
    elseif scope == "Timed access" then
      vim.ui.input({ prompt = "Minutes from approval (expiry stops the worker): " }, function(input)
        if not input then
          return
        end
        if not input:match("^[1-9]%d*$") then
          notify("Enter a positive number of minutes", vim.log.levels.WARN)
          return
        end
        answer.note = "minutes=" .. input
        session:respond(request.id, answer, cb)
      end)
    end
  end)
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
      permission_answer(session, request, o, cb)
      return true
    end
  end
  notify("this request does not offer " .. kind:gsub("_", " "), vim.log.levels.WARN)
  return false
end

local DECLINE = "Dismiss (decline)"
local READ =
  { id = "\0read", label = "Read the whole request first (the window above; then answer)" }

-- Longest title shown in a prompt; the whole of it is in the preview.
local PROMPT_TITLE = 160

--- Asks for a permission answer with the picker, showing the whole request
--- (agentcode.ui.card) in the preview window meanwhile. Every piece of
--- server text in the prompt and the items is on one line with control
--- characters visible (agentcode.pickers.select), and each option says what
--- its kind means.
local function choose_permission(session, request, cb)
  local p = request.permission or {}
  local item = request.item_id and session.state:item(request.item_id) or nil
  local lines = card.full(request, item)
  local pv = #lines > 1 and preview.open(request, lines) or nil
  local items = {}
  for _, o in ipairs(p.options or {}) do
    items[#items + 1] = o
  end
  if pv and pv.shortened then
    items[#items + 1] = READ
  end
  items[#items + 1] = { id = false, label = DECLINE }
  -- Our words first and short, the title last: a prompt cut to the
  -- screen's width (agentcode.pickers.fit_rows) cuts the server's text, not
  -- the hint. When the window is too small, the "Read the whole request
  -- first" choice says so too.
  local prompt = "agentcode: "
  if pv then
    prompt = pv.shortened and string.format("agentcode (all %d lines above): ", #lines)
      or "agentcode (all of it above): "
  end
  -- Raw: pickers.select makes the prompt visible, once.
  prompt = prompt .. text.shorten(p.title or "Permission", PROMPT_TITLE)
  pickers.select(items, {
    prompt = prompt,
    format_item = function(o)
      if o == READ or o.id == false then
        return o.label
      end
      return card.option_label(o)
    end,
  }, function(choice)
    if choice == READ then
      preview.focus(function()
        M.respond(session, request, cb)
      end)
      return
    end
    preview.close()
    if not choice then
      return
    end
    if choice.id == false then
      M.decline(session, request, cb)
    else
      permission_answer(session, request, choice, cb)
    end
  end)
end

local function ask_text(q, prompt, done)
  prompt = text.one_line(text.shorten(prompt, PROMPT_TITLE + 40))
  if q.secret then
    -- vim.ui.input cannot hide what is typed; inputsecret can.
    vim.schedule(function()
      local ok, typed = pcall(vim.fn.inputsecret, prompt)
      done(ok and typed or nil)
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
  local title = (q.header and (tostring(q.header) .. ": ") or "") .. tostring(q.text or "")
  local prompt =
    string.format("agentcode (%d/%d): %s ", index, total, text.shorten(title, PROMPT_TITLE))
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
    pickers.select(items, {
      prompt = prompt,
      format_item = function(o)
        local label = tostring(o.label)
        if o.description then
          label = label .. " — " .. tostring(o.description)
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
  -- A question the prompt cannot show whole (several lines, or long) is
  -- shown in the preview window while it is answered.
  for _, q in ipairs(qs) do
    local title = tostring(q.header or "") .. ": " .. tostring(q.text or "")
    if title:find("\n") or vim.fn.strchars(title) > PROMPT_TITLE then
      local lines = render.request(request).lines
      lines[#lines] = nil -- the key hints
      preview.open(request, lines)
      break
    end
  end
  local answers = vim.empty_dict()
  local i = 0
  local function next_question()
    i = i + 1
    local q = qs[i]
    if not q then
      preview.close()
      session:respond(request.id, { type = "answers", answers = answers }, cb)
      return
    end
    ask_question(q, i, #qs, function(answer, declined)
      if declined then
        preview.close()
        M.decline(session, request, cb)
      elseif answer == nil then
        preview.close()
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
  -- Asked again later (after reading it in the preview): the latest copy,
  -- which another editor may have answered meanwhile.
  local latest = session.state:request(request.id)
  if latest and latest.status ~= "open" then
    preview.close()
    notify("the request was answered meanwhile")
    return
  end
  request = latest or request
  if request.kind == "permission" then
    choose_permission(session, request, cb)
  elseif request.kind == "question" then
    answer_questions(session, request, cb)
  else
    pickers.select({ DECLINE_ITEM }, {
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
    what = "asks permission: " .. text.shorten((request.permission or {}).title or "", PROMPT_TITLE)
  elseif request.kind == "question" then
    local q = ((request.question or {}).questions or {})[1]
    what = "has a question" .. (q and (": " .. text.shorten(q.text, PROMPT_TITLE)) or "")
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
