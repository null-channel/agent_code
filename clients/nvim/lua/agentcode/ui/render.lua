-- Turns state into lines for the session buffer. Pure functions: no buffer
-- access, so rendering is tested by comparing text.
--
-- Every renderer returns a block: `{ lines = {...}, fold = n }`, where `fold`
-- (0-based, optional) is the first line of the block that belongs in a fold.
-- Lines never contain newlines. Rendering is chosen from item kind, tool kind
-- and capabilities, never from an agent's name.

local card = require("agentcode.ui.card")
local config = require("agentcode.config")
local format = require("agentcode.format")
local json = require("agentcode.json")

local M = {}

--- Splits text into lines; nil and "" give no lines.
---@param text string|nil
---@return string[]
function M.split(text)
  if text == nil or text == "" then
    return {}
  end
  return vim.split(tostring(text), "\n", { plain = true })
end

--- Like split, without the empty line a final newline leaves.
---@param text string|nil
---@return string[]
function M.split_body(text)
  local lines = M.split(text)
  if lines[#lines] == "" then
    lines[#lines] = nil
  end
  return lines
end

local function append(dst, src, prefix)
  for _, l in ipairs(src) do
    dst[#dst + 1] = (prefix or "") .. l
  end
  return dst
end

local function status_icon(status)
  return config.get().status_icons[status] or (status and ("[" .. status .. "]") or "")
end

local function tool_icon(kind)
  local icons = config.get().icons
  return icons[kind] or icons.default or "•"
end

-- ---------------------------------------------------------------------------
-- Header

local STATUS_WORD = { running = "working" }

--- The words the statusline and the header use for a session status.
---@param status string|nil
---@return string
function M.status_word(status)
  if status == nil then
    return "loading"
  end
  return STATUS_WORD[status] or status
end

--- A live question that can be answered while work continues.
function M.async_question(r)
  return r.kind == "question" and r.liveness == "live_async"
end

--- "agent · state · context · cost", as in the statusline.
---@param st agentcode.State
---@param conn string|nil a connection state to show instead of the status
---@param opts {model: boolean|nil}|nil model: show the model after the agent
---@return string
function M.summary(st, conn, opts)
  local s = st.session or {}
  local usage = s.usage or {}
  local running = st:running_turn()
  local ctx = (running and running.usage and running.usage.context) or usage.context
  local ctx_text = format.DASH
  if ctx and ctx.size and ctx.size > 0 then
    ctx_text = format.percent(ctx.used or 0, ctx.size)
  end
  local state_text = conn or M.status_word(s.status)
  local open = st:open_requests()
  if #open > 0 and not conn then
    if running and #vim.tbl_filter(M.async_question, open) == #open then
      state_text = "working (" .. #open .. (#open == 1 and " question)" or " questions)")
    else
      state_text = "waiting (" .. #open .. (#open == 1 and " request)" or " requests)")
    end
  end
  local parts = { s.agent_id or "?" }
  if opts and opts.model and s.config and s.config.model then
    parts[#parts + 1] = tostring(s.config.model)
  end
  return table.concat({
    table.concat(parts, " · "),
    state_text,
    ctx_text,
    format.cost(usage.cost, usage.billing).amount,
  }, " · ")
end

--- Which keys work, from the capabilities and the state.
---@param st agentcode.State
---@return string
function M.hints(st)
  local keys = config.get().keys
  local caps = st:capabilities()
  local parts = {}
  if st:running_turn() then
    if keys.stop then
      parts[#parts + 1] = keys.stop .. " stop"
    end
    if caps.steer then
      parts[#parts + 1] = "prompt adds to the running turn"
    end
  end
  return table.concat(parts, " · ")
end

--- The line for the session's last push (`workspace.pushed`), or nil.
---@param push table|nil WorkspacePushedData
---@return string|nil
function M.push_line(push)
  if type(push) ~= "table" then
    return nil
  end
  local branch = tostring(push.branch or "?")
  if push.error then
    return (push.automatic and "automatic push" or "push")
      .. " of "
      .. branch
      .. " failed: "
      .. tostring(push.error)
  end
  local commit = type(push.commit) == "string" and push.commit:sub(1, 7) or nil
  if push.pushed then
    return "pushed "
      .. branch
      .. (commit and (" (" .. commit .. ")") or "")
      .. (push.automatic and " after the turn" or "")
  end
  if commit then
    return "committed " .. commit .. " on " .. branch
  end
  return "nothing to push on " .. branch
end

---@param st agentcode.State
---@param conn string|nil
---@param where string|nil the computer the session is on, when not this one
---@return table block
function M.header(st, conn, where)
  local s = st.session or {}
  local lines = { "# " .. (s.title or "Untitled session"), M.summary(st, conn) }
  if where then
    lines[#lines + 1] = where
  end
  local push = M.push_line(st.last_push)
  if push then
    append(lines, M.split(push))
  end
  -- The quiet trust marker: the project has its own configuration that is
  -- not loaded.
  local marker = s.project_id and require("agentcode.trust").marker(s.project_id)
  if marker then
    lines[#lines + 1] = marker
  end
  if s.status == "error" and s.error then
    append(lines, M.split("error: " .. s.error))
  end
  if st.session and st.session.rate_limit and st.session.rate_limit.status ~= "allowed" then
    local rl = st.session.rate_limit
    local text = "rate limit: " .. tostring(rl.status)
    if rl.limit then
      text = text .. " (" .. rl.limit .. ")"
    end
    if rl.used_fraction then
      text = text
        .. " "
        .. format.percent(math.floor(rl.used_fraction * 1000 + 0.5), 1000)
        .. " used"
    end
    if rl.resets_at then
      text = text .. ", resets " .. rl.resets_at
    end
    lines[#lines + 1] = text
  end
  local hints = M.hints(st)
  if hints ~= "" then
    lines[#lines + 1] = hints
  end
  return { lines = lines }
end

---@param st agentcode.State
---@return table block
function M.older(st)
  local key = config.get().keys.older
  return {
    lines = { "… earlier items not loaded" .. (key and (" (" .. key .. " to load)") or "") },
  }
end

-- ---------------------------------------------------------------------------
-- Turns

---@param turn table
---@param ctx {waiting: boolean|nil}|nil waiting: a request of the turn is open
---@return table block
function M.turn(turn, ctx)
  ctx = ctx or {}
  local parts = { "## Turn " .. tostring((turn.index or 0) + 1) }
  if turn.status == "running" and ctx.waiting then
    parts[#parts + 1] = "waiting for you"
  elseif turn.status == "running" then
    parts[#parts + 1] = "working"
  elseif turn.status and turn.status ~= "completed" then
    parts[#parts + 1] = turn.status
  end
  if turn.rewound_at then
    parts[#parts + 1] = "undone"
  end
  local lines = { table.concat(parts, " · ") }
  if turn.status == "failed" and turn.error then
    append(lines, M.split("error: " .. turn.error))
  end
  return { lines = lines }
end

-- ---------------------------------------------------------------------------
-- Items

local function content_block(lines, b)
  local t = b.type
  if t == "text" then
    append(lines, M.split(b.text))
  elseif t == "file" then
    local r = b.range
    lines[#lines + 1] = "[file] "
      .. tostring(b.path)
      .. (r and string.format(":%d-%d", r.start_line or 0, r.end_line or 0) or "")
  elseif t == "selection" then
    local r = b.range or {}
    lines[#lines + 1] = string.format(
      "[selection] %s:%s-%s",
      tostring(b.path),
      tostring(r.start_line),
      tostring(r.end_line)
    )
    lines[#lines + 1] = "```"
    append(lines, M.split(b.text))
    lines[#lines + 1] = "```"
  elseif t == "image" then
    lines[#lines + 1] = "[image " .. tostring(b.media_type or "") .. "]"
  elseif t == "diagnostics" then
    lines[#lines + 1] = string.format("[diagnostics] %s (%d)", tostring(b.path), #(b.entries or {}))
  else
    lines[#lines + 1] = "[" .. tostring(t) .. "]"
  end
end

local function user_message(item)
  local lines = { "### You" }
  for _, b in ipairs(item.content or {}) do
    if type(b) == "table" then
      content_block(lines, b)
    end
  end
  return { lines = lines }
end

local function agent_message(item, ctx)
  local lines = { "### " .. (ctx.agent or "Agent") }
  local text = M.split(item.text)
  if #text == 0 and item.status == "in_progress" then
    text = { status_icon("in_progress") }
  end
  append(lines, text)
  return { lines = lines }
end

local function reasoning(item)
  local head = "∴ " .. (item.summarized and "Thought (summary)" or "Thinking")
  if item.status == "in_progress" then
    head = head .. " " .. status_icon("in_progress")
  end
  local body = M.split(item.text)
  if #body == 0 then
    return { lines = { head } }
  end
  local lines = { head }
  append(lines, body, "> ")
  return { lines = lines, fold = 1 }
end

local function tool_content(lines, c)
  local t = c.type
  if t == "text" then
    append(lines, M.split_body(c.text))
  elseif t == "diff" then
    lines[#lines + 1] = string.format(
      "%s +%s -%s",
      tostring(c.path),
      tostring(c.added or 0),
      tostring(c.removed or 0)
    )
    lines[#lines + 1] = "```diff"
    append(lines, M.split_body(c.unified))
    lines[#lines + 1] = "```"
  elseif t == "terminal" then
    lines[#lines + 1] = "```console"
    lines[#lines + 1] = "$ " .. tostring(c.command or "")
    append(lines, M.split_body(c.output))
    lines[#lines + 1] = "```"
    if c.exit_code ~= nil then
      lines[#lines + 1] = "exit " .. tostring(c.exit_code)
    end
  else
    lines[#lines + 1] = "[" .. tostring(t) .. "]"
  end
  if c.truncated then
    lines[#lines + 1] = "(shortened)"
  end
end

local function tool_call(item)
  local tool = item.tool or {}
  local head = string.format(
    "%s %s %s",
    tool_icon(tool.kind),
    tool.title or tool.name or "tool",
    status_icon(item.status)
  )
  local added, removed = 0, 0
  for _, c in ipairs(item.content or {}) do
    if type(c) == "table" and c.type == "diff" then
      added = added + (c.added or 0)
      removed = removed + (c.removed or 0)
    end
  end
  if added > 0 or removed > 0 then
    head = head .. string.format(" (+%d -%d)", added, removed)
  end
  local lines = { head }
  for _, loc in ipairs(item.locations or {}) do
    lines[#lines + 1] = "  " .. tostring(loc.path) .. (loc.line and (":" .. loc.line) or "")
  end
  local has_terminal = false
  for _, c in ipairs(item.content or {}) do
    if type(c) == "table" and c.type == "terminal" then
      has_terminal = true
    end
  end
  if item.input ~= nil and not has_terminal then
    local ok, text = pcall(json.encode, item.input)
    if ok then
      lines[#lines + 1] = "input: " .. text
    end
  end
  for _, c in ipairs(item.content or {}) do
    if type(c) == "table" then
      tool_content(lines, c)
    end
  end
  if #lines == 1 then
    return { lines = lines }
  end
  return { lines = lines, fold = 1 }
end

local PLAN_MARK = { completed = "[x]", in_progress = "[-]", pending = "[ ]" }

local function plan(item)
  local lines = { "**Plan**" }
  for _, e in ipairs(item.entries or {}) do
    lines[#lines + 1] = "- "
      .. (PLAN_MARK[e.status] or "[ ]")
      .. " "
      .. tostring(e.text or ""):gsub("\n", " ")
  end
  return { lines = lines }
end

local function notice(item)
  local text = M.split(item.text)
  local lines = {}
  local label = "> **" .. tostring(item.level or "info") .. "**"
  if item.code and item.code ~= "other" then
    label = label .. " (" .. tostring(item.code) .. ")"
  end
  lines[1] = label .. " " .. (text[1] or "")
  for i = 2, #text do
    lines[#lines + 1] = "> " .. text[i]
  end
  return { lines = lines }
end

local function unknown(item)
  return { lines = { "· " .. tostring(item.kind or "item") .. " (not shown by this version)" } }
end

local ITEM = {
  user_message = user_message,
  agent_message = agent_message,
  reasoning = reasoning,
  tool_call = tool_call,
  plan = plan,
  notice = notice,
}

--- Renders one item. `ctx.agent` names the agent for display.
---@param item table
---@param ctx {agent: string|nil, depth: integer|nil}
---@return table block
function M.item(item, ctx)
  ctx = ctx or {}
  local fn = ITEM[item.kind] or unknown
  local ok, block = pcall(fn, item, ctx)
  if not ok then
    block = unknown(item)
  end
  local depth = ctx.depth or 0
  if depth > 0 then
    local prefix = string.rep("│ ", depth)
    for i, l in ipairs(block.lines) do
      block.lines[i] = prefix .. l
    end
  end
  return block
end

-- ---------------------------------------------------------------------------
-- Requests

local OPTION_KEYS = { "allow_once", "allow_session", "allow_always", "deny", "deny_always" }

--- The key for a permission option kind, or nil.
---@param kind string|nil
---@return string|nil
function M.option_key(kind)
  for _, k in ipairs(OPTION_KEYS) do
    if k == kind then
      local key = config.get().keys[k]
      return key or nil
    end
  end
  return nil
end

local function resolution_text(r)
  local res = r.resolution
  if r.status == "expired" then
    return "expired"
  end
  if type(res) ~= "table" then
    return tostring(r.status)
  end
  local by = r.resolved_by and r.resolved_by.client and (" by " .. r.resolved_by.client) or ""
  if res.type == "declined" then
    return "dismissed" .. by
  end
  if res.type == "option" then
    for _, o in ipairs((r.permission or {}).options or {}) do
      if o.id == res.option_id then
        return tostring(o.label) .. by
      end
    end
    return tostring(res.option_id) .. by
  end
  if res.type == "answers" then
    return "answered" .. by
  end
  return tostring(res.type) .. by
end

local function question_lines(lines, q, answers)
  local head = "  " .. (q.header and (q.header .. ": ") or "") .. tostring(q.text or "")
  append(lines, M.split(head))
  if answers then
    local a = answers[q.id]
    if a then
      local labels = {}
      for _, id in ipairs(a.option_ids or {}) do
        local label = id
        for _, o in ipairs(q.options or {}) do
          if o.id == id then
            label = o.label
          end
        end
        labels[#labels + 1] = label
      end
      if a.text and not q.secret then
        labels[#labels + 1] = a.text
      elseif a.text then
        labels[#labels + 1] = "(hidden)"
      end
      lines[#lines + 1] = "    → " .. table.concat(labels, ", ")
    end
    return
  end
  for i, o in ipairs(q.options or {}) do
    lines[#lines + 1] = string.format(
      "    %d. %s%s",
      i,
      tostring(o.label),
      o.description and (" — " .. tostring(o.description)) or ""
    )
  end
  if q.allow_other or #(q.options or {}) == 0 then
    lines[#lines + 1] = "    (free text" .. (q.secret and ", hidden" or "") .. ")"
  end
end

--- Renders a request: open ones with their options and keys, others as a
--- summary. An open permission shows everything it is about (see
--- agentcode.ui.card): the description and the linked tool call's whole
--- input, with a long body folded behind a line that says so.
---@param r table
---@param ctx {answering: boolean|nil, item: table|nil}|nil item: the linked tool call
---@return table block
function M.request(r, ctx)
  ctx = ctx or {}
  local keys = config.get().keys
  local lines = {}
  local open = r.status == "open"
  local fold, fold_end
  if r.kind == "permission" then
    local p = r.permission or {}
    local title = tostring(p.title or "Permission")
    if not open then
      return { lines = { string.format("⚑ %s — %s", title, resolution_text(r)) } }
    end
    lines[1] = "⚑ Permission: " .. title
    local body, bfold, bend = card.folded(card.body(r, ctx.item))
    if bfold then
      fold, fold_end = #lines + bfold, #lines + bend
    end
    append(lines, body)
    local choices = {}
    for _, o in ipairs(p.options or {}) do
      local key = M.option_key(o.kind)
      choices[#choices + 1] = (key and ("[" .. key .. "] ") or "") .. card.option_label(o)
    end
    if keys.decline then
      choices[#choices + 1] = "[" .. keys.decline .. "] dismiss"
    end
    if keys.respond then
      choices[#choices + 1] = "[" .. keys.respond .. "] choose"
    end
    lines[#lines + 1] = "  " .. table.concat(choices, "  ")
  elseif r.kind == "question" then
    local qs = (r.question or {}).questions or {}
    if not open then
      lines[1] = "? Question — " .. resolution_text(r)
      local res = r.resolution
      if type(res) == "table" and res.type == "answers" then
        for _, q in ipairs(qs) do
          question_lines(lines, q, res.answers or {})
        end
      end
      return { lines = lines }
    end
    lines[1] = M.async_question(r) and "? Question — reply while the agent works" or "? Question"
    for _, q in ipairs(qs) do
      question_lines(lines, q, nil)
    end
    local choices = {}
    if keys.respond then
      choices[#choices + 1] = "[" .. keys.respond .. "] answer"
    end
    if keys.decline then
      choices[#choices + 1] = "[" .. keys.decline .. "] dismiss"
    end
    lines[#lines + 1] = "  " .. table.concat(choices, "  ")
  else
    if not open then
      return { lines = { "· request (" .. tostring(r.kind) .. ") — " .. resolution_text(r) } }
    end
    lines[1] = "· request (" .. tostring(r.kind) .. "): not supported by this version"
    if keys.decline then
      lines[2] = "  [" .. keys.decline .. "] dismiss"
    end
  end
  if ctx.answering then
    lines[1] = lines[1] .. " (answering…)"
  end
  return { lines = lines, fold = fold, fold_end = fold_end }
end

return M
