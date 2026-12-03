-- The preview window of `:AgentCode respond`: the whole request, in a split
-- above every other window, while the person chooses an answer. It shows
-- the server's text inertly (agentcode.text.visible, no modeline, no
-- concealing) and closes when the answer is given or the choice cancelled.
-- When the request is longer than the window, the choice offers to read it
-- first: the window then takes the focus, scrolls like any buffer, and the
-- respond key in it asks again.

local config = require("agentcode.config")
local text = require("agentcode.text")

local api = vim.api

local M = {}

---@type {buf: integer, win: integer|nil, request_id: string, lines: integer, shortened: boolean}|nil
M.current = nil

local function valid_win(win)
  return win ~= nil and api.nvim_win_is_valid(win)
end

--- Closes the preview, if one is open.
function M.close()
  local cur = M.current
  M.current = nil
  if not cur then
    return
  end
  if valid_win(cur.win) and #api.nvim_list_wins() > 1 then
    pcall(api.nvim_win_close, cur.win, true)
  end
  if api.nvim_buf_is_valid(cur.buf) then
    pcall(api.nvim_buf_delete, cur.buf, { force = true })
  end
end

--- The preview's buffer for `lines`, made visible and read-only.
local function make_buf(lines)
  local buf = api.nvim_create_buf(false, true)
  local bo = vim.bo[buf]
  bo.buftype = "nofile"
  bo.bufhidden = "wipe"
  bo.swapfile = false
  -- Server text: no modeline in it may take effect.
  bo.modeline = false
  local shown = {}
  for i, l in ipairs(lines) do
    shown[i] = text.visible(l)
  end
  api.nvim_buf_set_lines(buf, 0, -1, false, shown)
  bo.modifiable = false
  pcall(api.nvim_buf_set_name, buf, "agentcode://request")
  return buf
end

--- Shows `lines` (one request) in the preview window, replacing any
--- preview open before. Returns the preview; `shortened` is true when the
--- window is too small for all the lines.
---@param request table
---@param lines string[]
---@return {buf: integer, win: integer|nil, request_id: string, lines: integer, shortened: boolean}
function M.open(request, lines)
  M.close()
  local buf = make_buf(lines)
  local max = math.max(3, math.floor(vim.o.lines * 0.5))
  local height = math.min(#lines, max)
  local ok, win = pcall(api.nvim_open_win, buf, false, {
    split = "above",
    win = -1,
    height = height,
  })
  if not ok then
    win = nil
  else
    require("agentcode.ui.window").set_local(win, {
      wrap = true,
      linebreak = true,
      conceallevel = 0,
      foldenable = false,
      number = false,
      relativenumber = false,
      signcolumn = "no",
      list = false,
      spell = false,
      winfixheight = true,
    })
  end
  M.current = {
    buf = buf,
    win = win,
    request_id = request.id,
    lines = #lines,
    -- Wrapped lines can need more rows than there are lines: count rows.
    shortened = not win or (#lines > height) or M.rows(win, buf) > height,
  }
  return M.current
end

--- The screen rows the buffer's lines take in the window.
---@param win integer
---@param buf integer
---@return integer
function M.rows(win, buf)
  local ok, res = pcall(api.nvim_win_text_height, win, { start_row = 0, end_row = -1 })
  if ok and type(res) == "table" and res.all then
    return res.all
  end
  return api.nvim_buf_line_count(buf)
end

--- Moves the focus to the preview so the whole request can be read; the
--- respond key there runs `again()`, `q` closes it.
---@param again fun()
function M.focus(again)
  local cur = M.current
  if not cur then
    return again()
  end
  if not valid_win(cur.win) then
    local ok, win = pcall(api.nvim_open_win, cur.buf, true, { split = "above", win = -1 })
    cur.win = ok and win or nil
  end
  if not cur.win then
    return again()
  end
  api.nvim_set_current_win(cur.win)
  local keys = config.get().keys
  local function map(lhs, fn, desc)
    if lhs then
      vim.keymap.set("n", lhs, fn, { buffer = cur.buf, nowait = true, silent = true, desc = desc })
    end
  end
  map(keys.respond, function()
    again()
  end, "agentcode: answer the request")
  map(keys.close or "q", M.close, "agentcode: close")
  text.notify(
    string.format(
      "the whole request (%d lines) is in this window; %s answers it, %s closes it",
      cur.lines,
      tostring(keys.respond),
      tostring(keys.close or "q")
    )
  )
end

return M
