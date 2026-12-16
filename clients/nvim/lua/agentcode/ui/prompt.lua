-- The prompt buffer: a normal, editable buffer under the session buffer.
-- <CR> in normal mode and <C-s> in any mode send it to the current session;
-- the buffer clears on send and keeps a history to step through. Blocks
-- attached with `:'<,'>AgentCode ask` go with the next prompt.

local config = require("agentcode.config")
local context = require("agentcode.context")

local api = vim.api

local M = {}

M.buf = nil ---@type integer|nil
M.history = {} ---@type string[]
M.hist_pos = nil ---@type integer|nil
M.draft = nil ---@type string[]|nil
M.attachments = {} ---@type table[]

local function sessions()
  return require("agentcode.sessions")
end

local function notify(msg, level)
  require("agentcode.text").notify(msg, level)
end

local function set_text(lines)
  if M.buf and api.nvim_buf_is_valid(M.buf) then
    api.nvim_buf_set_lines(M.buf, 0, -1, false, lines)
  end
end

--- The prompt's text.
---@return string
function M.text()
  if not (M.buf and api.nvim_buf_is_valid(M.buf)) then
    return ""
  end
  return table.concat(api.nvim_buf_get_lines(M.buf, 0, -1, false), "\n")
end

--- Remembers a sent prompt.
---@param text string
function M.remember(text)
  if text == "" or M.history[#M.history] == text then
    return
  end
  table.insert(M.history, text)
  local max = config.get().history_size or 100
  while #M.history > max do
    table.remove(M.history, 1)
  end
end

--- Steps back through the history.
function M.history_prev()
  if #M.history == 0 then
    return
  end
  if M.hist_pos == nil then
    M.draft = vim.split(M.text(), "\n", { plain = true })
    M.hist_pos = #M.history
  elseif M.hist_pos > 1 then
    M.hist_pos = M.hist_pos - 1
  end
  set_text(vim.split(M.history[M.hist_pos], "\n", { plain = true }))
end

--- Steps forward through the history, back to the draft at the end.
function M.history_next()
  if M.hist_pos == nil then
    return
  end
  if M.hist_pos < #M.history then
    M.hist_pos = M.hist_pos + 1
    set_text(vim.split(M.history[M.hist_pos], "\n", { plain = true }))
  else
    M.hist_pos = nil
    set_text(M.draft or { "" })
    M.draft = nil
  end
end

local function redraw()
  pcall(vim.cmd.redrawstatus)
  if M.buf and api.nvim_buf_is_valid(M.buf) then
    for _, win in ipairs(vim.fn.win_findbuf(M.buf)) do
      pcall(api.nvim__redraw, { win = win, winbar = true })
    end
  end
end

--- Adds a content block to send with the next prompt. The same block twice
--- is kept once.
---@param block table
function M.attach(block)
  for _, b in ipairs(M.attachments) do
    if vim.deep_equal(b, block) then
      return
    end
  end
  table.insert(M.attachments, block)
  redraw()
end

--- Adds a file reference for an `@path` mention in the prompt text. It is
--- sent only while the mention is still in the text.
---@param path string
function M.add_mention(path)
  for _, b in ipairs(M.attachments) do
    if b.type == "file" and b.path == path and b._mention then
      return
    end
  end
  table.insert(M.attachments, { type = "file", path = path, _mention = "@" .. path })
  redraw()
end

--- Removes attachment `i`.
---@param i integer
function M.remove_attachment(i)
  if M.attachments[i] then
    table.remove(M.attachments, i)
    redraw()
  end
end

--- Picks an attachment to remove (or all of them).
function M.manage_attachments()
  if #M.attachments == 0 then
    notify("nothing is attached")
    return
  end
  local items = {}
  for i, b in ipairs(M.attachments) do
    items[#items + 1] = { index = i, label = "Remove " .. context.describe(b) }
  end
  items[#items + 1] = { all = true, label = "Remove all" }
  require("agentcode.pickers").select(items, {
    prompt = "agentcode: attachments",
    format_item = function(item)
      return item.label
    end,
  }, function(choice)
    if not choice then
      return
    elseif choice.all then
      M.attachments = {}
      redraw()
    else
      M.remove_attachment(choice.index)
    end
  end)
end

--- The blocks to send for `text`: the attachments (a mention only while the
--- text still holds it), then the text.
---@param text string
---@return table[] blocks, table[] kept the attachments used
function M.blocks(text, attachments)
  local blocks, kept = {}, {}
  for _, b in ipairs(attachments) do
    if not b._mention or text:find(b._mention, 1, true) then
      local copy = {}
      for k, v in pairs(b) do
        if type(k) ~= "string" or k:sub(1, 1) ~= "_" then
          copy[k] = v
        end
      end
      blocks[#blocks + 1] = copy
      kept[#kept + 1] = b
    end
  end
  if vim.trim(text) ~= "" then
    blocks[#blocks + 1] = context.text(text)
  end
  return blocks, kept
end

--- Sends text with the attachments to the current session. The prompt buffer
--- clears at once; if sending fails the attachments come back, and so does
--- the text when the prompt is still empty (it is in the history too).
---@param text string|nil the text; the buffer's text when nil
---@param cb fun(err: table|nil)|nil
function M.send(text, cb)
  local from_buffer = text == nil
  text = text or M.text()
  local trimmed = vim.trim(text)
  if trimmed == "" and #M.attachments == 0 then
    return
  end
  local session = sessions().current()
  if not session then
    notify("no session; start one with :AgentCode new", vim.log.levels.WARN)
    return
  end
  local attachments = M.attachments
  local blocks = M.blocks(text, attachments)
  M.attachments = {}
  M.remember(text)
  M.hist_pos, M.draft = nil, nil
  if from_buffer then
    set_text({ "" })
  end
  redraw()
  session:send(blocks, function(err)
    if err then
      -- Put back what was attached (ahead of anything attached since), and
      -- the text if nothing new was typed.
      local restored = vim.list_extend(vim.deepcopy(attachments), M.attachments)
      M.attachments = restored
      local restored_text = false
      if from_buffer and vim.trim(M.text()) == "" then
        set_text(vim.split(text, "\n", { plain = true }))
        restored_text = true
      end
      notify(
        "not sent: "
          .. tostring(err.message)
          .. (
            restored_text and " (the prompt and its attachments are back)"
            or (
              " (attachments are back; "
              .. tostring(config.get().keys.history_prev)
              .. " in the prompt brings the text back)"
            )
          ),
        vim.log.levels.WARN
      )
    end
    redraw()
    if cb then
      cb(err)
    end
  end)
end

--- The prompt window's winbar: where the prompt goes and what goes with it.
---@return string
function M.winbar()
  local parts = { "Prompt" }
  local session = sessions().current()
  if session then
    local st = session.state
    local title = st.session and st.session.title or session.id
    parts[1] = "Prompt → " .. title
    for _, r in ipairs(st:open_requests()) do
      if require("agentcode.ui.render").async_question(r) then
        parts[#parts + 1] = "Question open · :AgentCode respond"
        break
      end
    end
    if st:running_turn() then
      if session:capabilities().steer then
        parts[#parts + 1] = "adds to the running turn"
      else
        parts[#parts + 1] = "turn running (" .. tostring(config.get().keys.stop) .. " stops it)"
      end
    end
  end
  for _, b in ipairs(M.attachments) do
    parts[#parts + 1] = "+" .. context.describe(b)
  end
  local key = config.get().keys.attachments
  if #M.attachments > 0 and key then
    parts[#parts + 1] = "(" .. key .. " removes)"
  end
  -- The winbar reads this as a format string again (`%{%...%}`): one line,
  -- control characters visible, every `%` doubled.
  return require("agentcode.text").statusline_escape(table.concat(parts, " · "))
end

local function stop()
  local session = sessions().current()
  if session then
    session:interrupt()
  end
end

--- The prompt buffer, created on first use.
---@return integer
function M.get_buf()
  if M.buf and api.nvim_buf_is_valid(M.buf) then
    return M.buf
  end
  local buf = api.nvim_create_buf(false, true)
  pcall(api.nvim_buf_set_name, buf, "agentcode://prompt")
  vim.bo[buf].buftype = "nofile"
  vim.bo[buf].bufhidden = "hide"
  vim.bo[buf].swapfile = false
  vim.bo[buf].modeline = false
  vim.bo[buf].filetype = "markdown"
  local keys = config.get().keys
  local function map(modes, lhs, fn, desc)
    if lhs then
      vim.keymap.set(modes, lhs, fn, { buffer = buf, silent = true, desc = "agentcode: " .. desc })
    end
  end
  map("n", keys.send, function()
    M.send()
  end, "send the prompt")
  map({ "n", "i", "v", "s" }, keys.send_any_mode, function()
    local mode = vim.fn.mode()
    if mode:sub(1, 1) == "i" then
      vim.cmd.stopinsert()
    elseif mode ~= "n" then
      api.nvim_feedkeys(api.nvim_replace_termcodes("<Esc>", true, false, true), "n", false)
    end
    M.send()
  end, "send the prompt")
  map("n", keys.history_prev, M.history_prev, "previous prompt")
  map("n", keys.history_next, M.history_next, "next prompt")
  map("n", keys.stop, stop, "stop the running turn")
  map("n", keys.attachments, M.manage_attachments, "remove attachments")
  M.buf = buf
  require("agentcode.ui.complete").attach(buf)
  return buf
end

--- For tests.
function M._reset()
  if M.buf and api.nvim_buf_is_valid(M.buf) then
    pcall(api.nvim_buf_delete, M.buf, { force = true })
  end
  M.buf = nil
  M.history = {}
  M.hist_pos = nil
  M.draft = nil
  M.attachments = {}
end

return M
