-- How usage numbers are shown, the same in every client (docs/metrics.md
-- section 1). Tested against crates/ac-usage/format-vectors.json.

local M = {}

M.DASH = "—"

M.LABELS = {
  tokens = "Tokens in / out",
  cost = "Cost",
  time = "Time",
  turns = "Turns and tool calls",
  changes = "Changes",
  context = "Context",
}

M.COST_LABELS = {
  reported = "reported",
  estimated = "estimated",
  not_available = "not available",
  subscription = "included in subscription",
  mixed = "mixed billing",
}

local floor = math.floor

local function int(n)
  return string.format("%d", n)
end

local function is_num(v)
  return type(v) == "number" and v == v and v ~= math.huge and v ~= -math.huge
end

--- An integer with a comma between groups of three digits.
---@param n number
---@return string
function M.count(n)
  if not is_num(n) then
    return M.DASH
  end
  local sign = n < 0 and "-" or ""
  local digits = int(math.abs(floor(n)))
  local out = digits:reverse():gsub("(%d%d%d)", "%1,"):reverse()
  if out:sub(1, 1) == "," then
    out = out:sub(2)
  end
  return sign .. out
end

local UNITS = { { 1e3, "k" }, { 1e6, "M" }, { 1e9, "B" }, { 1e12, "T" } }

--- A short form: 640, 1.5k, 18k, 1.3M.
---@param n number
---@return string
function M.compact(n)
  if not is_num(n) then
    return M.DASH
  end
  if n < 1000 then
    return int(n)
  end
  local ui = 1
  for i, unit in ipairs(UNITS) do
    if unit[1] <= n then
      ui = i
    end
  end
  while true do
    local u, suffix = UNITS[ui][1], UNITS[ui][2]
    local tenths = floor((10 * n + u / 2) / u)
    if tenths < 100 then
      local whole, frac = floor(tenths / 10), tenths % 10
      if frac == 0 then
        return int(whole) .. suffix
      end
      return int(whole) .. "." .. int(frac) .. suffix
    end
    local whole = floor((n + u / 2) / u)
    if whole >= 1000 and UNITS[ui + 1] then
      ui = ui + 1
    else
      return int(whole) .. suffix
    end
  end
end

--- An amount of money: $0.0421, $1.50, $1,234.57.
---@param amount number
---@param currency string|nil defaults to USD
---@return string
function M.money(amount, currency)
  if not is_num(amount) then
    return M.DASH
  end
  if amount < 0 then
    return "-" .. M.money(-amount, currency)
  end
  local symbol = "$"
  if currency and currency ~= "USD" then
    symbol = currency .. " "
  end
  local cents = floor(amount * 100 + 0.5)
  if cents >= 100 then
    return string.format("%s%s.%02d", symbol, M.count(floor(cents / 100)), cents % 100)
  end
  local t = floor(amount * 10000 + 0.5)
  if t == 0 then
    if amount == 0 then
      return symbol .. "0.00"
    end
    return "<" .. symbol .. "0.0001"
  end
  local s = string.format("%04d", t)
  while #s > 2 and s:sub(-1) == "0" do
    s = s:sub(1, -2)
  end
  return symbol .. "0." .. s
end

--- A share of a whole, rounded half up: 5%, <1%.
---@param used number
---@param size number
---@return string
function M.percent(used, size)
  if not is_num(used) or not is_num(size) or size == 0 then
    return M.DASH
  end
  local pct = floor((200 * used + size) / (2 * size))
  if pct == 0 and used > 0 then
    return "<1%"
  end
  return int(pct) .. "%"
end

--- Milliseconds as 1m 21s; smaller units are dropped, not rounded.
---@param ms number
---@return string
function M.duration(ms)
  if not is_num(ms) then
    return M.DASH
  end
  if ms == 0 then
    return "0s"
  end
  if ms < 1000 then
    return "<1s"
  end
  local s = floor(ms / 1000)
  if s < 60 then
    return int(s) .. "s"
  end
  if s < 3600 then
    local m, r = floor(s / 60), s % 60
    return r == 0 and (int(m) .. "m") or string.format("%dm %ds", m, r)
  end
  local h, m = floor(s / 3600), floor((s % 3600) / 60)
  return m == 0 and (int(h) .. "h") or string.format("%dh %dm", h, m)
end

--- A cost with its label and the text shown in a table cell.
---@param cost table|nil {amount, currency, source}
---@param billing string|nil
---@return {amount: string, label: string, text: string}
function M.cost(cost, billing)
  local L = M.COST_LABELS
  local money = cost and M.money(cost.amount, cost.currency)
  if billing == "subscription" then
    if cost then
      return {
        amount = "about " .. money,
        label = L.subscription,
        -- The figure first: a narrow window then cuts the words, not the figure.
        text = "about " .. money .. " at API prices (" .. L.subscription .. ")",
      }
    end
    return { amount = M.DASH, label = L.subscription, text = L.subscription }
  end
  if not cost then
    return { amount = M.DASH, label = L.not_available, text = M.DASH }
  end
  if billing == "mixed" then
    return {
      amount = "about " .. money,
      label = L.mixed,
      text = "about " .. money .. " (" .. L.mixed .. ")",
    }
  end
  if cost.source == "reported" then
    return { amount = money, label = L.reported, text = money }
  end
  return {
    amount = "about " .. money,
    label = L.estimated,
    text = "about " .. money .. " (" .. L.estimated .. ")",
  }
end

local function plural(n, one)
  return M.count(n) .. " " .. one .. (n == 1 and "" or "s")
end

local function compact_or_dash(n)
  if n == nil then
    return M.DASH
  end
  return M.compact(n)
end

--- The six usage numbers as text.
---@param usage table|nil
---@param turns integer|nil the number of turns in a total; nil for one turn
---@return {tokens: string, cost: string, time: string, turns: string, changes: string, context: string}
function M.usage(usage, turns)
  usage = usage or {}
  local out = {}
  local t = usage.tokens
  if t == nil then
    out.tokens = M.DASH
  else
    local s = compact_or_dash(t.input) .. " in / " .. compact_or_dash(t.output) .. " out"
    if t.cache_read ~= nil then
      s = s .. ", " .. M.compact(t.cache_read) .. " cache read"
    end
    if t.cache_write ~= nil then
      s = s .. ", " .. M.compact(t.cache_write) .. " cache write"
    end
    out.tokens = s
  end
  out.cost = M.cost(usage.cost, usage.billing).text
  local d = usage.duration_ms
  if d == nil then
    out.time = M.DASH
  else
    out.time = string.format(
      "%s (%s working, %s waiting)",
      M.duration(d.total),
      M.duration(d.working),
      M.duration(d.waiting)
    )
  end
  local calls = usage.tool_calls
  if turns ~= nil and calls ~= nil then
    out.turns = plural(turns, "turn") .. ", " .. plural(calls, "tool call")
  elseif turns ~= nil then
    out.turns = plural(turns, "turn") .. ", " .. M.DASH .. " tool calls"
  elseif calls ~= nil then
    out.turns = plural(calls, "tool call")
  else
    out.turns = M.DASH
  end
  local c = usage.changes
  if c == nil then
    out.changes = M.DASH
  else
    out.changes = string.format(
      "%s, +%s -%s",
      plural(c.files or 0, "file"),
      M.count(c.added or 0),
      M.count(c.removed or 0)
    )
  end
  local ctx = usage.context
  if ctx == nil or not ctx.size or ctx.size == 0 then
    out.context = M.DASH
  else
    out.context = M.percent(ctx.used or 0, ctx.size) .. " of " .. M.compact(ctx.size)
  end
  return out
end

return M
