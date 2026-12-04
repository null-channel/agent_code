-- `:AgentCode usage`: a scratch window with the six usage numbers for the
-- current session, then totals by day, agent, model and project from
-- `usage/summary` (docs/metrics.md section 1). Numbers are formatted by
-- agentcode.format, so labels and dashes match every other client. `<CR>` on
-- a total lists the turns behind it (`usage/turns`), `-` goes back, `R`
-- reloads and `q` closes.

local client = require("agentcode.client")
local config = require("agentcode.config")
local format = require("agentcode.format")
local text = require("agentcode.text")

local api = vim.api

local M = {}

M.buf = nil ---@type integer|nil
M.rows = {} ---@type table<integer, table> what each line drills into
M.stack = {} ---@type table[] views to go back to
M.view = nil ---@type table|nil the current view: {kind="summary"} or {kind="turns", ...}

local GROUPS = {
  { by = "day", title = "By day" },
  { by = "agent", title = "By agent" },
  { by = "model", title = "By model" },
  { by = "project", title = "By project" },
}

local function notify(msg, level)
  require("agentcode.text").notify(msg, level)
end

--- An RFC 3339 UTC time `days` days before now, or nil for "all".
---@param since string|nil "7d", "30d", "all"
---@return string|nil
function M.since_time(since)
  local days = since and tonumber(tostring(since):match("^(%d+)d$"))
  if not days then
    return nil
  end
  local t = os.time() - days * 86400
  return os.date("!%Y-%m-%dT%H:%M:%SZ", t)
end

--- The UTC bounds of a local calendar day "YYYY-MM-DD".
---@param day string
---@return string|nil since, string|nil until
function M.day_bounds(day)
  local y, m, d = day:match("^(%d+)-(%d+)-(%d+)$")
  if not y then
    return nil, nil
  end
  local start = os.time({ year = tonumber(y), month = tonumber(m), day = tonumber(d), hour = 0 })
  local stop = os.time({ year = tonumber(y), month = tonumber(m), day = tonumber(d) + 1, hour = 0 })
  return os.date("!%Y-%m-%dT%H:%M:%SZ", start), os.date("!%Y-%m-%dT%H:%M:%SZ", stop)
end

local function pad(text, width)
  local w = vim.fn.strdisplaywidth(text)
  if w >= width then
    return text
  end
  return text .. string.rep(" ", width - w)
end

--- Lines for the six numbers of one usage, labelled.
---@param usage table|nil
---@param turns integer|nil
---@return string[]
function M.six(usage, turns)
  local f = format.usage(usage, turns)
  local L = format.LABELS
  local width = 0
  for _, k in ipairs({ "tokens", "cost", "time", "turns", "changes", "context" }) do
    width = math.max(width, vim.fn.strdisplaywidth(L[k]))
  end
  local out = {}
  for _, k in ipairs({ "tokens", "cost", "time", "turns", "changes", "context" }) do
    out[#out + 1] = "  " .. pad(L[k], width) .. "  " .. f[k]
  end
  local cost = format.cost(usage and usage.cost, usage and usage.billing)
  out[#out + 1] = "  " .. pad("", width) .. "  cost: " .. cost.label
  return out
end

--- A table: a header row and one row per entry; columns padded.
---@param header string[]
---@param rows string[][]
---@return string[]
function M.table(header, rows)
  local widths = {}
  for i, h in ipairs(header) do
    widths[i] = vim.fn.strdisplaywidth(h)
  end
  for _, r in ipairs(rows) do
    for i, cell in ipairs(r) do
      widths[i] = math.max(widths[i] or 0, vim.fn.strdisplaywidth(cell))
    end
  end
  local function line(cells)
    local parts = {}
    for i, c in ipairs(cells) do
      parts[i] = i == #cells and c or pad(c, widths[i])
    end
    return (("  " .. table.concat(parts, "  ")):gsub("%s+$", ""))
  end
  local out = { line(header) }
  for _, r in ipairs(rows) do
    out[#out + 1] = line(r)
  end
  return out
end

local COLUMNS = { "Tokens in / out", "Cost", "Time", "Turns and tool calls", "Changes", "Context" }

local function group_row(name, g)
  local f = format.usage(g.usage, g.turns)
  return { text.one_line(name), f.tokens, f.cost, f.time, f.turns, f.changes, f.context }
end

-- Why a row's model calls were made, when it is not a turn: such a row has tokens and cost
-- but no time, and would otherwise read as a turn that took none.
local PURPOSES = { title = "session title", compaction = "compaction" }

--- The model cell of one usage row, with the row's purpose when it is not a turn.
---@param r table a `usage/turns` row
---@return string
function M.model_cell(r)
  local model = r.model and text.one_line(r.model) or format.DASH
  local purpose = r.purpose
  if type(purpose) ~= "string" or purpose == "" or purpose == "turn" then
    return model
  end
  return model .. " (" .. text.one_line(PURPOSES[purpose] or purpose) .. ")"
end

local function turn_row(r)
  local f = format.usage(r.usage, nil)
  local when = text.one_line((tostring(r.started_at or ""):gsub("T", " "):gsub("%.%d+Z$", "Z")))
  return {
    when,
    M.model_cell(r),
    f.tokens,
    f.cost,
    f.time,
    f.turns,
    f.changes,
    f.context,
  }
end

local function ensure_buf()
  if M.buf and api.nvim_buf_is_valid(M.buf) then
    return M.buf
  end
  local buf = api.nvim_create_buf(false, true)
  pcall(api.nvim_buf_set_name, buf, "agentcode://usage")
  -- Labels are the server's text: no modeline in them may take effect.
  vim.bo[buf].modeline = false
  vim.bo[buf].buftype = "nofile"
  vim.bo[buf].bufhidden = "hide"
  vim.bo[buf].swapfile = false
  vim.bo[buf].modifiable = false
  vim.bo[buf].filetype = "markdown"
  local keys = config.get().keys
  local function map(lhs, fn, desc)
    if lhs then
      vim.keymap.set("n", lhs, fn, { buffer = buf, silent = true, desc = "agentcode: " .. desc })
    end
  end
  map(keys.usage_open, M.drill, "list the turns behind this total")
  map(keys.usage_back, M.back, "back")
  map(keys.usage_refresh, function()
    M.render(M.view)
  end, "reload")
  map(keys.close, M.close, "close")
  M.buf = buf
  return buf
end

local function set_lines(lines, rows)
  local buf = ensure_buf()
  -- Labels come from the server (session titles, model ids) and were made
  -- visible where they were put in (text.one_line); a newline cannot go
  -- into a buffer line, so the guard catches anything that was not.
  for i, line in ipairs(lines) do
    lines[i] = text.guard(line)
  end
  vim.bo[buf].modifiable = true
  api.nvim_buf_set_lines(buf, 0, -1, false, lines)
  vim.bo[buf].modifiable = false
  M.rows = rows or {}
end

--- The window showing the usage buffer, opened when needed.
local function show()
  local buf = ensure_buf()
  local win = vim.fn.bufwinid(buf)
  if win == -1 then
    vim.cmd("botright split")
    win = api.nvim_get_current_win()
    api.nvim_win_set_buf(win, buf)
    api.nvim_win_set_height(win, math.max(12, math.floor(vim.o.lines * 0.5)))
    require("agentcode.ui.window").set_local(win, {
      wrap = false,
      number = false,
      relativenumber = false,
      signcolumn = "no",
      list = false,
      spell = false,
      conceallevel = 0,
    })
  else
    api.nvim_set_current_win(win)
  end
end

local function hint()
  local k = config.get().keys
  return string.format(
    "%s turns · %s back · %s reload · %s close",
    tostring(k.usage_open),
    tostring(k.usage_back),
    tostring(k.usage_refresh),
    tostring(k.close)
  )
end

--- Loads every group and draws the summary.
---@param view table {kind="summary", since=string|nil}
local function render_summary(view)
  local since_time = M.since_time(view.since)
  local results, pending, failed = {}, #GROUPS, nil
  for _, g in ipairs(GROUPS) do
    client.call("usage/summary", { group_by = g.by, since = since_time }, function(err, res)
      results[g.by] = res
      failed = failed or err
      pending = pending - 1
      if pending > 0 then
        return
      end
      if M.view ~= view then
        return
      end
      local lines, rows = { "# Usage", hint(), "" }, {}
      local s = require("agentcode.sessions").current()
      if s and s.state.session then
        local info = s.state.session
        lines[#lines + 1] = "## This session: " .. text.one_line(info.title or s.id)
        vim.list_extend(lines, M.six(info.usage, #s.state.turns))
        rows[#lines] = nil
        lines[#lines + 1] = ""
      end
      if failed then
        lines[#lines + 1] = "Totals could not be loaded: " .. text.one_line(failed.message)
      end
      local period = view.since and view.since ~= "all" and (" (last " .. view.since .. ")")
        or " (all time)"
      for _, gdef in ipairs(GROUPS) do
        local r = results[gdef.by]
        if r then
          lines[#lines + 1] = "## " .. gdef.title .. period
          local header = { (gdef.title:gsub("^By ", ""):gsub("^%l", string.upper)) }
          vim.list_extend(header, COLUMNS)
          local trs = {}
          for _, grp in ipairs(r.groups or {}) do
            trs[#trs + 1] = group_row(grp.label or grp.key, grp)
          end
          if #trs == 0 then
            lines[#lines + 1] = "  no turns"
          else
            trs[#trs + 1] = group_row("Total", r.total or {})
            local tl = M.table(header, trs)
            lines[#lines + 1] = tl[1]
            for i, grp in ipairs(r.groups or {}) do
              lines[#lines + 1] = tl[i + 1]
              rows[#lines] = { by = gdef.by, key = grp.key, label = grp.label or grp.key }
            end
            lines[#lines + 1] = tl[#tl]
          end
          lines[#lines + 1] = ""
        end
      end
      lines[#lines + 1] = "Changes count a file once for each turn that touched it. "
        .. "Context is the latest value, not a sum."
      set_lines(lines, rows)
    end)
  end
end

--- Loads and draws the turns behind one total.
---@param view table {kind="turns", by, key, label, since}
local function render_turns(view)
  local params = { limit = 200 }
  if view.by == "day" then
    params.since, params["until"] = M.day_bounds(view.key)
  else
    params.since = M.since_time(view.since)
    local field = ({
      agent = "agent_id",
      model = "model",
      project = "project_id",
      session = "session_id",
    })[view.by]
    if field then
      params.filter = { [field] = view.key }
    end
  end
  client.call("usage/turns", params, function(err, res)
    if M.view ~= view then
      return
    end
    local lines = { "# Usage: " .. view.by .. " " .. tostring(view.label), hint(), "" }
    if err then
      lines[#lines + 1] = "Could not load the turns: " .. text.one_line(err.message)
      return set_lines(lines)
    end
    local rows = {}
    for _, r in ipairs((res and res.items) or {}) do
      rows[#rows + 1] = turn_row(r)
    end
    if #rows == 0 then
      lines[#lines + 1] = "  no turns"
    else
      local header = { "Started", "Model" }
      vim.list_extend(header, COLUMNS)
      vim.list_extend(lines, M.table(header, rows))
      if res.next_cursor then
        lines[#lines + 1] = "  … more turns (agentcode usage export --format csv has them all)"
      end
    end
    set_lines(lines)
  end)
end

--- Draws a view (the summary when nil).
---@param view table|nil
function M.render(view)
  view = view or { kind = "summary", since = config.get().usage.since }
  M.view = view
  set_lines({ "# Usage", "", "loading…" })
  if view.kind == "turns" then
    render_turns(view)
  else
    render_summary(view)
  end
end

--- Opens the usage window. `since` is "7d", "30d" or "all".
---@param since string|nil
function M.open(since)
  M.stack = {}
  show()
  M.render({ kind = "summary", since = since or config.get().usage.since })
end

--- Lists the turns behind the total on the cursor line.
function M.drill()
  local row = M.rows[api.nvim_win_get_cursor(0)[1]]
  if not row then
    notify("move to a row of a total to see its turns")
    return
  end
  table.insert(M.stack, M.view)
  M.render({
    kind = "turns",
    by = row.by,
    key = row.key,
    label = row.label,
    since = M.view and M.view.since,
  })
end

--- Goes back to the previous view.
function M.back()
  local prev = table.remove(M.stack)
  if prev then
    M.render(prev)
  end
end

function M.close()
  if M.buf and api.nvim_buf_is_valid(M.buf) then
    for _, win in ipairs(vim.fn.win_findbuf(M.buf)) do
      if #api.nvim_list_wins() > 1 then
        pcall(api.nvim_win_close, win, true)
      end
    end
  end
end

--- For tests: the buffer's text.
---@return string
function M.text()
  if not (M.buf and api.nvim_buf_is_valid(M.buf)) then
    return ""
  end
  return table.concat(api.nvim_buf_get_lines(M.buf, 0, -1, false), "\n")
end

return M
