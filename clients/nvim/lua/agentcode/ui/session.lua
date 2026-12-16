-- The session buffer: a scratch buffer, not modifiable by the user, filetype
-- markdown, showing one session as a list of blocks (header, turns, items,
-- requests). Each block owns a line range tracked by an extmark at its first
-- line; every block ends with one blank line that separates it from the next.
--
-- Changes are coalesced: the session only marks the view dirty, and a timer
-- (config.flush_ms, about 30 times a second) redraws what changed, writing
-- only the lines that differ. A view whose cursor is on the last line keeps
-- following the end; one the user scrolled up is left alone.
--
-- Invariants the line arithmetic relies on: the header is always the first
-- block, every block has at least one line of content, and block marks have
-- left gravity. A block is replaced from its first changed line to the end
-- of its content (never its trailing blank line), inserted before the blank
-- line of the block above it, and deleted together with the blank line above
-- it, so no edit ever starts at another block's mark.

local config = require("agentcode.config")
local render = require("agentcode.ui.render")
local text = require("agentcode.text")
local ts_key = require("agentcode.state").ts_key

local api = vim.api
local uv = vim.uv or vim.loop

local M = {}

M.ns = api.nvim_create_namespace("agentcode.session")

---@type table<string, agentcode.View> by session id
M.views = {}
---@type table<integer, agentcode.View> by buffer
M.by_buf = {}

-- Hooks other modules set (agentcode/init.lua wires them): on_create(view)
-- for buffer keys, on_flush(view) after each redraw (request keys),
-- on_request_opened(view, request).
M.hooks = {}

---@class agentcode.Block
---@field key string
---@field mark integer
---@field lines string[]
---@field fold integer|nil
---@field fold_end integer|nil the line after the fold (0-based); the block's end when nil

---@class agentcode.View
---@field session agentcode.Session
---@field buf integer
---@field blocks agentcode.Block[]
---@field by_key table<string, agentcode.Block>
---@field by_mark table<integer, agentcode.Block>
---@field timer uv.uv_timer_t|nil
---@field scheduled boolean
---@field flushes integer
local View = {}
View.__index = View
M.View = View

local function slice(list, from)
  local out = {}
  for i = from, #list do
    out[#out + 1] = list[i]
  end
  return out
end

-- The options a window showing a session buffer gets, local to the buffer
-- in that window (agentcode.ui.window).
M.window_options = {
  foldmethod = "expr",
  foldexpr = "v:lua.require'agentcode.ui.session'.foldexpr(v:lnum)",
  foldlevel = 0,
  foldenable = true,
  wrap = true,
  linebreak = true,
  number = false,
  relativenumber = false,
  signcolumn = "no",
  spell = false,
  list = false,
  -- Markdown concealing would hide characters of what the agent wrote,
  -- such as a backslash in a command: show every character.
  conceallevel = 0,
}

--- The window options for a window showing a session buffer.
---@param win integer
function M.setup_window(win)
  require("agentcode.ui.window").set_local(win, M.window_options)
end

--- The view of a session, created on first use.
---@param session agentcode.Session
---@return agentcode.View
function M.get(session)
  local view = M.views[session.id]
  if view and api.nvim_buf_is_valid(view.buf) then
    return view
  end
  view = M.new(session)
  M.views[session.id] = view
  return view
end

---@param session agentcode.Session
---@return agentcode.View
function M.new(session)
  local buf = api.nvim_create_buf(false, true)
  pcall(api.nvim_buf_set_name, buf, "agentcode://session/" .. session.id)
  local bo = vim.bo[buf]
  bo.buftype = "nofile"
  bo.bufhidden = "hide"
  bo.swapfile = false
  bo.undolevels = -1
  -- The text is the server's: no modeline in it may take effect.
  bo.modeline = false
  bo.modifiable = false
  bo.filetype = "markdown"
  local self = setmetatable({
    session = session,
    buf = buf,
    blocks = {},
    by_key = {},
    by_mark = {},
    timer = nil,
    scheduled = false,
    flushes = 0,
    unsub = {},
  }, View)
  M.by_buf[buf] = self
  self.unsub[#self.unsub + 1] = session:on("change", function()
    self:schedule()
  end)
  self.unsub[#self.unsub + 1] = session:on("request_opened", function(request)
    if M.hooks.on_request_opened then
      M.hooks.on_request_opened(self, request)
    end
  end)
  api.nvim_create_autocmd("BufWinEnter", {
    buffer = buf,
    callback = function()
      M.setup_window(api.nvim_get_current_win())
    end,
  })
  api.nvim_create_autocmd("BufWipeout", {
    buffer = buf,
    callback = function()
      self:dispose()
    end,
  })
  if M.hooks.on_create then
    M.hooks.on_create(self)
  end
  self:flush()
  return self
end

function View:dispose()
  for _, f in ipairs(self.unsub) do
    f()
  end
  self.unsub = {}
  if self.timer and not self.timer:is_closing() then
    self.timer:stop()
    self.timer:close()
  end
  self.timer = nil
  M.by_buf[self.buf] = nil
  if M.views[self.session.id] == self then
    M.views[self.session.id] = nil
  end
end

--- Windows showing this view.
---@return integer[]
function View:windows()
  if not api.nvim_buf_is_valid(self.buf) then
    return {}
  end
  return vim.fn.win_findbuf(self.buf)
end

---@return boolean
function View:is_visible()
  return #self:windows() > 0
end

--- Asks for a redraw on the next tick of the flush timer.
function View:schedule()
  if self.scheduled then
    return
  end
  self.scheduled = true
  if not self.timer then
    self.timer = uv.new_timer()
  end
  if not self.timer then
    vim.schedule(function()
      self:flush()
    end)
    return
  end
  self.timer:start(config.get().flush_ms or 33, 0, function()
    vim.schedule(function()
      self:flush()
    end)
  end)
end

-- ---------------------------------------------------------------------------
-- Block positions

---@param i integer
---@return integer row 0-based first row of block i
function View:row_of(i)
  local pos = api.nvim_buf_get_extmark_by_id(self.buf, M.ns, self.blocks[i].mark, {})
  return pos[1]
end

---@param i integer
---@return integer row 0-based row after block i's trailing blank line
function View:end_of(i)
  if self.blocks[i + 1] then
    return self:row_of(i + 1)
  end
  return api.nvim_buf_line_count(self.buf)
end

--- The block holding a 0-based row, and its first row.
---@param row integer
---@return agentcode.Block|nil, integer|nil
function View:block_at(row)
  local marks = api.nvim_buf_get_extmarks(self.buf, M.ns, { row, 0 }, { 0, 0 }, { limit = 1 })
  local m = marks[1]
  if not m then
    return nil, nil
  end
  return self.by_mark[m[1]], m[2]
end

-- ---------------------------------------------------------------------------
-- Block edits

--- A block's lines as the buffer can hold them. Every line passes through
--- agentcode.text.visible: a newline in a one-line field from the server (a
--- title, a label), which a buffer line cannot hold, shows as ⏎, so one bad
--- field cannot stop every redraw; escape sequences, other control
--- characters and direction overrides show as visible symbols. A new
--- table: the block's own lines stay raw, so each is made visible once.
local function content(block)
  local lines = {}
  for i, line in ipairs(block.lines) do
    lines[i] = text.visible(line)
  end
  if #lines == 0 then
    lines[1] = ""
  end
  return lines
end

--- Records block i, whose visible `lines` start at `row`.
function View:add_block(i, key, block, row, lines)
  local mark = api.nvim_buf_set_extmark(self.buf, M.ns, row, 0, { right_gravity = false })
  local b = {
    key = key,
    mark = mark,
    lines = lines,
    fold = block.fold,
    fold_end = block.fold_end,
  }
  table.insert(self.blocks, i, b)
  self.by_key[key] = b
  self.by_mark[mark] = b
end

--- Replaces everything with the given blocks in one write.
function View:rebuild(desired)
  api.nvim_buf_clear_namespace(self.buf, M.ns, 0, -1)
  self.blocks, self.by_key, self.by_mark = {}, {}, {}
  local all, rows, rendered, shown = {}, {}, {}, {}
  for i, d in ipairs(desired) do
    rendered[i] = d.render()
    shown[i] = content(rendered[i])
    rows[i] = #all
    vim.list_extend(all, shown[i])
    all[#all + 1] = ""
  end
  api.nvim_buf_set_lines(self.buf, 0, -1, false, all)
  for i, d in ipairs(desired) do
    self:add_block(i, d.key, rendered[i], rows[i], shown[i])
  end
end

--- Writes block i's new lines, from the first line that differs.
function View:update(i, block)
  local b = self.blocks[i]
  local new, old = content(block), b.lines
  b.fold = block.fold
  b.fold_end = block.fold_end
  local p, n = 1, math.min(#old, #new)
  while p <= n and old[p] == new[p] do
    p = p + 1
  end
  if p > #old and p > #new then
    return
  end
  local s = self:row_of(i)
  api.nvim_buf_set_lines(self.buf, s + p - 1, s + #old, false, slice(new, p))
  b.lines = new
end

--- Inserts a block at position i (i >= 2: the header is always first).
function View:insert(i, key, block)
  local row
  if self.blocks[i] then
    row = self:row_of(i)
  else
    row = api.nvim_buf_line_count(self.buf)
  end
  local shown = content(block)
  local lines = { "" }
  vim.list_extend(lines, shown)
  api.nvim_buf_set_lines(self.buf, row - 1, row - 1, false, lines)
  self:add_block(i, key, block, row, shown)
end

--- Deletes block i (i >= 2) with the blank line above it.
function View:delete(i)
  local b = self.blocks[i]
  local s, e = self:row_of(i), self:end_of(i)
  api.nvim_buf_del_extmark(self.buf, M.ns, b.mark)
  api.nvim_buf_set_lines(self.buf, s - 1, e - 1, false, {})
  table.remove(self.blocks, i)
  self.by_key[b.key] = nil
  self.by_mark[b.mark] = nil
end

-- ---------------------------------------------------------------------------
-- What to show

local function item_depth(st, item)
  local depth, seen = 0, {}
  local parent = item.parent_id
  while parent and depth < 4 and not seen[parent] do
    seen[parent] = true
    local p = st:item(parent)
    if not p then
      break
    end
    depth = depth + 1
    parent = p.parent_id
  end
  return depth
end

--- The blocks to show, in order, each with a key and a render function.
---@return {key: string, render: fun(): table}[]
function View:desired()
  local session = self.session
  local st = session.state
  local client = require("agentcode.client")
  local agent = st.session and st.session.agent_id
  local out = {}
  local function add(key, fn)
    out[#out + 1] = { key = key, render = fn }
  end
  add("header", function()
    local conn = client.is_disconnected() and "reconnecting" or nil
    -- A session on another computer says which, and when that computer
    -- is not connected, says so in place of its status.
    local machines = require("agentcode.machines")
    local mid = session.unavailable or machines.of_session(session)
    local where
    if mid then
      where = "on " .. machines.name(mid)
      if not conn and (session.unavailable or not machines.connected(mid)) then
        conn = machines.name(mid) .. " is not connected"
      end
    end
    return render.header(st, conn, where)
  end)
  if st.has_older then
    add("older", function()
      return render.older(st)
    end)
  end
  local by_item, by_turn, placed = {}, {}, {}
  for _, r in ipairs(st.requests) do
    if r.status == "open" and render.async_question(r) then
      -- Leave it unplaced until the end, just above the prompt. Once closed,
      -- its record goes back beside the message that asked it.
    elseif r.item_id and st:item(r.item_id) then
      by_item[r.item_id] = by_item[r.item_id] or {}
      table.insert(by_item[r.item_id], r)
    elseif r.turn_id then
      by_turn[r.turn_id] = by_turn[r.turn_id] or {}
      table.insert(by_turn[r.turn_id], r)
    end
  end
  local function add_request(r)
    placed[r.id] = true
    add("req:" .. r.id, function()
      return render.request(r, {
        answering = session.answering[r.id],
        item = r.item_id and st:item(r.item_id) or nil,
      })
    end)
  end
  local function add_item(item)
    add("item:" .. item.id, function()
      return render.item(item, { agent = agent, depth = item_depth(st, item) })
    end)
    for _, r in ipairs(by_item[item.id] or {}) do
      add_request(r)
    end
  end
  local waiting = {}
  for _, r in ipairs(st:open_requests()) do
    if r.turn_id and not render.async_question(r) then
      waiting[r.turn_id] = true
    end
  end
  for _, turn in ipairs(st.turns) do
    add("turn:" .. turn.id, function()
      return render.turn(turn, { waiting = waiting[turn.id] })
    end)
    -- A request not about an item goes where it happened among the items.
    local loose, next_loose = by_turn[turn.id] or {}, 1
    for _, item in ipairs(st:turn_items(turn.id)) do
      while loose[next_loose] and ts_key(loose[next_loose].created_at) < ts_key(item.created_at) do
        add_request(loose[next_loose])
        next_loose = next_loose + 1
      end
      add_item(item)
    end
    for i = next_loose, #loose do
      if not placed[loose[i].id] then
        add_request(loose[i])
      end
    end
  end
  for _, item in ipairs(st:orphan_items()) do
    add_item(item)
  end
  for _, r in ipairs(st.requests) do
    if not placed[r.id] then
      add_request(r)
    end
  end
  return out
end

-- ---------------------------------------------------------------------------
-- Redraw

--- Brings the buffer up to date now.
function View:flush()
  self.scheduled = false
  if not api.nvim_buf_is_valid(self.buf) then
    return
  end
  local st = self.session.state
  local changes = st:take_changes()
  local buf = self.buf
  local follow = {}
  local last = api.nvim_buf_line_count(buf)
  for _, win in ipairs(self:windows()) do
    follow[win] = api.nvim_win_get_cursor(win)[1] >= last
  end

  local dirty = {}
  for id in pairs(changes.items) do
    dirty["item:" .. id] = true
  end
  for id in pairs(changes.turns) do
    dirty["turn:" .. id] = true
  end
  for id in pairs(changes.requests) do
    dirty["req:" .. id] = true
    -- The turn's heading says whether it waits for an answer.
    local r = st:request(id)
    if r and r.turn_id then
      dirty["turn:" .. r.turn_id] = true
    end
  end
  for _, r in ipairs(st:open_requests()) do
    dirty["req:" .. r.id] = true
  end
  dirty.header = true
  dirty.older = true

  local desired = self:desired()
  local old_header = self.blocks[1] and self.blocks[1].lines
  vim.bo[buf].modifiable = true
  local ok, err = pcall(function()
    if changes.reset or #self.blocks == 0 then
      self:rebuild(desired)
    else
      self:reconcile(desired, dirty)
    end
  end)
  vim.bo[buf].modifiable = false
  self.flushes = self.flushes + 1
  if not ok then
    -- Never leave a half-drawn buffer: draw everything again.
    vim.bo[buf].modifiable = true
    pcall(self.rebuild, self, desired)
    vim.bo[buf].modifiable = false
    require("agentcode.text").notify("redraw failed: " .. tostring(err), vim.log.levels.DEBUG)
  end

  local count = api.nvim_buf_line_count(buf)
  for win, f in pairs(follow) do
    if f and api.nvim_win_is_valid(win) then
      pcall(api.nvim_win_set_cursor, win, { count, 0 })
    end
  end
  if M.hooks.on_flush then
    M.hooks.on_flush(self)
  end
  if not vim.deep_equal(old_header, self.blocks[1] and self.blocks[1].lines) then
    pcall(vim.cmd.redrawstatus)
  end
end

function View:reconcile(desired, dirty)
  for j, d in ipairs(desired) do
    local cur = self.blocks[j]
    if cur and cur.key == d.key then
      if dirty[d.key] then
        self:update(j, d.render())
      end
    elseif self.by_key[d.key] then
      while self.blocks[j].key ~= d.key do
        self:delete(j)
      end
      if dirty[d.key] then
        self:update(j, d.render())
      end
    else
      self:insert(j, d.key, d.render())
    end
  end
  while #self.blocks > #desired do
    self:delete(#self.blocks)
  end
end

-- ---------------------------------------------------------------------------
-- Folding

--- 'foldexpr' for session windows: each block's detail lines form a fold.
---@param lnum integer
---@return string|integer
function M.foldexpr(lnum)
  local view = M.by_buf[api.nvim_get_current_buf()]
  if not view then
    return 0
  end
  local row = lnum - 1
  local b, start = view:block_at(row)
  if not b or not b.fold or not start then
    return 0
  end
  local rel = row - start
  if rel < b.fold or rel >= (b.fold_end or #b.lines) then
    return 0
  end
  if rel == b.fold then
    return ">1"
  end
  return 1
end

--- The text of the buffer, for tests and debugging.
---@return string[]
function View:lines()
  return api.nvim_buf_get_lines(self.buf, 0, -1, false)
end

return M
