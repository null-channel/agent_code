-- Text from the server, made safe to show. Everything the server sends is
-- untrusted: file names and paths, session titles, agent and tool text,
-- permission titles and option labels, question text, model names. None of
-- it may ever become a command, and none of it may change how other text
-- reads.
--
--   visible(s)   one buffer line: control characters (ESC, CR, NUL, DEL,
--                the C1 range) become visible symbols (␛ ␍ ␀ ␡ <U+0085>),
--                and so do bidirectional overrides and invisible format
--                characters (<U+202E>). A tab stays a tab.
--   lines(s)     text split into such lines; a CRLF line end is dropped.
--   one_line(s)  for a prompt, a picker item, a notification: like
--                visible, newlines shown as ⏎ and tabs as ␉, optionally
--                capped in length with the cut said in words.
--   has_control(s)  true when `s` holds anything visible() would change.
--
-- Commands are never built from such text: the plugin uses the API
-- functions that take arguments as data (see :h agentcode-security).

local M = {}

local NEWLINE = "⏎"
local TAB = "␉"

-- U+2400 + code: the Control Pictures block (␀ … ␟), and ␡ for DEL.
local function picture(byte)
  if byte == 127 then
    return "␡"
  end
  return "\226\144" .. string.char(0x80 + byte)
end

local function codepoint(cp)
  return string.format("<U+%04X>", cp)
end

-- Multi-byte sequences shown as their code point: C1 controls (U+0080 to
-- U+009F), the bidirectional controls (U+061C, U+200E, U+200F, U+202A to
-- U+202E, U+2066 to U+2069), line and paragraph separators (U+2028,
-- U+2029), and invisible format characters that hide text or split words
-- (U+200B, U+2060, U+FEFF).
local function multibyte(s)
  -- C1: 0xC2 0x80..0x9F.
  s = s:gsub("\194([\128-\159])", function(b)
    return codepoint(b:byte())
  end)
  -- U+061C: 0xD8 0x9C.
  s = s:gsub("\216\156", codepoint(0x061C))
  -- U+2000..U+206F: 0xE2 0x80..0x81 xx.
  s = s:gsub("\226([\128\129])([\128-\191])", function(b2, b3)
    local cp = 0x2000 + (b2:byte() - 0x80) * 64 + (b3:byte() - 0x80)
    if
      cp == 0x200B
      or cp == 0x200E
      or cp == 0x200F
      or (cp >= 0x2028 and cp <= 0x202E)
      or cp == 0x2060
      or (cp >= 0x2066 and cp <= 0x2069)
    then
      return codepoint(cp)
    end
    return nil
  end)
  -- U+FEFF: 0xEF 0xBB 0xBF.
  s = s:gsub("\239\187\191", codepoint(0xFEFF))
  return s
end

-- Bytes that start something visible() changes.
local SUSPECT = "[%z\1-\8\10-\31\127\194\216\226\239]"

--- True when `s` holds a control character or one of the invisible or
--- direction-changing characters visible() shows. Tabs do not count.
---@param s any
---@return boolean
function M.has_control(s)
  s = tostring(s)
  if not s:find(SUSPECT) then
    return false
  end
  return M.visible(s) ~= s
end

--- One buffer line with every control character shown as a symbol. A tab
--- stays a tab; a newline (which a buffer line cannot hold) shows as ⏎.
---@param s any
---@return string
function M.visible(s)
  s = tostring(s == nil and "" or s)
  if not s:find(SUSPECT) then
    return s
  end
  s = s:gsub("\n", NEWLINE)
  s = s:gsub("[%z\1-\8\11-\31\127]", function(c)
    return picture(c:byte())
  end)
  return (multibyte(s))
end

--- Text split into buffer lines, each made visible. A CR right before a
--- newline (a CRLF line end) is dropped, any other CR shows as ␍. Nil and
--- "" give no lines.
---@param s any
---@return string[]
function M.lines(s)
  if s == nil or s == "" then
    return {}
  end
  local out = vim.split(tostring(s), "\n", { plain = true })
  for i, line in ipairs(out) do
    if i < #out and line:sub(-1) == "\r" then
      line = line:sub(1, -2)
    end
    out[i] = M.visible(line)
  end
  return out
end

--- Text on one line, for a prompt, a picker item or a notification:
--- newlines show as ⏎, tabs as ␉ and other control characters as symbols,
--- so no text can put other text on a line of its own (a fake choice under
--- a prompt). With `max` (in characters) longer text is cut and ends with
--- "… (N more characters)", so a cut is never silent.
---@param s any
---@param max integer|nil
---@return string
function M.one_line(s, max)
  s = tostring(s == nil and "" or s)
  s = s:gsub("\r\n", "\n")
  s = s:gsub("\t", TAB)
  s = M.visible(s)
  if max and vim.fn.strchars(s) > max then
    local rest = vim.fn.strchars(s) - max
    s = vim.fn.strcharpart(s, 0, max) .. "… (" .. rest .. " more characters)"
  end
  return s
end

--- One-line text cut to at most `cells` screen cells, ending with
--- "… (N more characters)" when cut (or a bare "…" when even that does not
--- fit). For a line printed where the screen wraps it, such as the built-in
--- vim.ui.select's list: text that fits on one screen row cannot put other
--- text at the start of a row of its own (a fake choice), however it is
--- padded.
---@param s string one line (see one_line)
---@param cells integer
---@return string
function M.fit(s, cells)
  local width = vim.fn.strdisplaywidth
  if cells < 1 then
    return ""
  end
  if width(s) <= cells then
    return s
  end
  local total = vim.fn.strchars(s)
  local function cut(k)
    return vim.fn.strcharpart(s, 0, k) .. "… (" .. (total - k) .. " more characters)"
  end
  -- The longest head whose cut form fits.
  local lo, hi = -1, total - 1
  while lo < hi do
    local mid = math.floor((lo + hi + 1) / 2)
    if width(cut(mid)) <= cells then
      lo = mid
    else
      hi = mid - 1
    end
  end
  if lo >= 0 then
    return cut(lo)
  end
  -- Too narrow for the words: a bare ellipsis.
  local k = total
  while k > 0 and width(vim.fn.strcharpart(s, 0, k) .. "…") > cells do
    k = k - 1
  end
  local out = vim.fn.strcharpart(s, 0, k) .. "…"
  return width(out) <= cells and out or ""
end

--- Shows a message, flattened to one line: `agentcode: <msg>`.
---@param msg any
---@param level integer|nil
function M.notify(msg, level)
  vim.notify("agentcode: " .. M.one_line(msg), level or vim.log.levels.INFO)
end

--- Text for a statusline, winbar or tabline format string: one line, and
--- every `%` doubled so nothing in it reads as a format item.
---@param s any
---@return string
function M.statusline_escape(s)
  return (M.one_line(s):gsub("%%", "%%%%"))
end

return M
