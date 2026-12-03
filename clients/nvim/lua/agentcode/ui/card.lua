-- What a permission request is about, in full: the request's description
-- and the linked tool call's whole input (every line of a command, the path
-- and the diff of an edit), for the request card in the session buffer and
-- for `:AgentCode respond`. A title is one line chosen by the driver and may
-- leave out what matters (a second line of a command); the person must see
-- everything that will run before answering.
--
-- Pure functions: lines out, no buffer access. Lines may hold any text from
-- the server; the session buffer and the preview window make them visible
-- (agentcode.text.visible) when they write them.

local json = require("agentcode.json")

local M = {}

-- Detail lines shown before the rest goes into a fold.
M.VISIBLE = 12
-- Lines of one value shown at most; the cut is said in words.
M.MAX_VALUE_LINES = 2000
-- A string value longer than this goes on lines of its own.
local INLINE = 120

local BAR = "  │ "

-- What an option kind means, in the words the card checks labels against.
M.KIND_TEXT = {
  allow_once = "allow once",
  allow_session = "allow for this session",
  allow_always = "always allow",
  deny = "deny",
  deny_always = "always deny",
}

--- An option's label, followed by what its kind means when the label does
--- not say exactly that, so a label from the driver cannot pose as another
--- kind of answer: "Allow once", "Yes, go ahead (allow once)".
---@param o table a PermissionOption
---@return string
function M.option_label(o)
  local label = tostring(o.label or o.id or "?")
  local meaning = M.KIND_TEXT[o.kind] or (o.kind and tostring(o.kind):gsub("_", " ")) or nil
  if not meaning or vim.trim(label):lower() == meaning then
    return label
  end
  return label .. " (" .. meaning .. ")"
end

local function split(text)
  local out = vim.split(tostring(text), "\n", { plain = true })
  if #out > 1 and out[#out] == "" then
    out[#out] = nil
  end
  return out
end

--- Adds a block of lines under a bar, cut at MAX_VALUE_LINES with a line
--- saying how many were left out.
local function bar_lines(out, lines)
  local n = #lines
  local shown = math.min(n, M.MAX_VALUE_LINES)
  for i = 1, shown do
    out[#out + 1] = BAR .. lines[i]
  end
  if n > shown then
    out[#out + 1] = string.format("  (shortened here: %d more lines not shown)", n - shown)
  end
end

--- `key: value` for a short one-line string, else `key:` and the value's
--- lines under a bar.
local function value_lines(out, key, v)
  if type(v) == "string" then
    local lines = split(v)
    if #lines == 1 and #v <= INLINE then
      out[#out + 1] = "  " .. key .. ": " .. v
    else
      out[#out + 1] = string.format("  %s: (%d line%s)", key, #lines, #lines == 1 and "" or "s")
      bar_lines(out, lines)
    end
    return
  end
  local ok, encoded = pcall(json.encode, v)
  encoded = ok and encoded or tostring(v)
  if #encoded <= INLINE then
    out[#out + 1] = "  " .. key .. ": " .. encoded
    return
  end
  out[#out + 1] = "  " .. key .. ":"
  local pok, pretty = pcall(json.pretty, v)
  bar_lines(out, pok and pretty or split(encoded))
end

local function sorted_keys(t)
  local keys = {}
  for k in pairs(t) do
    keys[#keys + 1] = k
  end
  table.sort(keys, function(a, b)
    return tostring(a) < tostring(b)
  end)
  return keys
end

--- The strings of a tool call's input, to skip content that repeats one.
local function input_strings(input)
  local set = {}
  if type(input) == "string" then
    set[input] = true
  elseif type(input) == "table" then
    for _, v in pairs(input) do
      if type(v) == "string" then
        set[v] = true
      end
    end
  end
  return set
end

--- The lines describing the tool call a request is about: which tool, its
--- whole input, the commands and diffs it shows, the files it names.
---@param item table|nil the linked tool_call item
---@return string[]
function M.tool_lines(item)
  local out = {}
  if type(item) ~= "table" or item.kind ~= "tool_call" then
    return out
  end
  local tool = item.tool or {}
  local head = "  tool: " .. tostring(tool.name or "?") .. " · " .. tostring(tool.kind or "?")
  if tool.title then
    head = head .. " · " .. tostring(tool.title)
  end
  out[1] = head
  local input = item.input
  if type(input) == "table" and not vim.islist(input) then
    for _, k in ipairs(sorted_keys(input)) do
      value_lines(out, tostring(k), input[k])
    end
  elseif input ~= nil then
    value_lines(out, "input", input)
  end
  local seen = input_strings(input)
  for _, c in ipairs(item.content or {}) do
    if type(c) == "table" then
      if c.type == "terminal" and c.command and not seen[c.command] then
        value_lines(out, "command", c.command)
      elseif c.type == "diff" then
        out[#out + 1] = string.format(
          "  diff: %s +%s -%s",
          tostring(c.path),
          tostring(c.added or 0),
          tostring(c.removed or 0)
        )
        bar_lines(out, split(c.unified or ""))
        if c.truncated then
          out[#out + 1] = "  (shortened by the server: the head and the tail of the diff are shown)"
        end
      end
    end
  end
  for _, loc in ipairs(item.locations or {}) do
    out[#out + 1] = "  file: " .. tostring(loc.path) .. (loc.line and (":" .. loc.line) or "")
  end
  return out
end

--- Everything a permission request says below its title: the description
--- and the linked tool call.
---@param request table
---@param item table|nil the linked tool_call item
---@return string[]
function M.body(request, item)
  local p = request.permission or {}
  local out = {}
  if p.description ~= nil and p.description ~= "" then
    for _, l in ipairs(split(p.description)) do
      out[#out + 1] = "  " .. l
    end
  end
  vim.list_extend(out, M.tool_lines(item))
  return out
end

--- The card's body with the part past VISIBLE lines folded: `lines`, and
--- `fold`/`fold_end` (0-based offsets into `lines`, nil when it all shows).
--- The fold's first line says how much it holds, so a closed fold reads as
--- "⋯ 30 more lines of this request", never as the end of it.
---@param body string[]
---@return string[] lines, integer|nil fold, integer|nil fold_end
function M.folded(body)
  -- A fold of one or two lines would hide less than it says.
  if #body <= M.VISIBLE + 2 then
    return body, nil, nil
  end
  local out = {}
  for i = 1, M.VISIBLE do
    out[i] = body[i]
  end
  local rest = #body - M.VISIBLE
  local fold = #out
  out[#out + 1] = string.format(
    "  ⋯ %d more lines of this request, folded here: zo shows them, zc folds them again",
    rest
  )
  for i = M.VISIBLE + 1, #body do
    out[#out + 1] = body[i]
  end
  return out, fold, #out
end

--- The whole request as lines, nothing folded: for the preview window.
---@param request table
---@param item table|nil
---@return string[]
function M.full(request, item)
  local p = request.permission or {}
  local lines = { "⚑ Permission: " .. tostring(p.title or "Permission") }
  vim.list_extend(lines, M.body(request, item))
  local options = {}
  for _, o in ipairs(p.options or {}) do
    options[#options + 1] = M.option_label(o)
  end
  if #options > 0 then
    lines[#lines + 1] = "  options: " .. table.concat(options, " · ")
  end
  return lines
end

return M
