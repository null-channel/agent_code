-- Text from the server, made safe to show. Everything the server sends is
-- untrusted: file names and paths, session titles, agent and tool text,
-- permission titles and option labels, question text, model names. None of
-- it may ever become a command, and none of it may change how other text
-- reads.
--
--   visible(s)   one buffer line: control characters (ESC, CR, NUL, DEL,
--                the C1 range) become visible symbols (␛ ␍ ␀ ␡ <U+0085>),
--                and so do bidirectional overrides and invisible format
--                characters (<U+202E>, <U+200D>, <U+00AD>, <U+E0041>). A
--                tab stays a tab.
--   lines(s)     text split into such lines; a CRLF line end is dropped.
--   one_line(s)  for a prompt, a picker item, a notification: like
--                visible, newlines shown as ⏎ and tabs as ␉, optionally
--                capped in length with the cut said in words.
--   has_control(s)  true when `s` holds a control, invisible or
--                direction-changing character (what visible() shows as a
--                symbol). Tabs do not count.
--
-- The symbols are this plugin's markers, so a value that already holds one
-- is shown so that it cannot be taken for an escaped character: a literal
-- ⏎, ␉, ␛ (any of the Control Pictures this plugin writes) shows as its
-- code point (<U+23CE>), and a literal "<U+...>" shows its "<" as
-- <U+003C>. Every "<U+...>" and every marker symbol on screen therefore
-- stands for a character that was really there. It follows that text must
-- be made visible exactly once, from the raw value: a second pass would
-- show the first pass's markers as code points.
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
-- U+009F), the soft hyphen (U+00AD), the bidirectional controls (U+061C,
-- U+200E, U+200F, U+202A to U+202E, U+2066 to U+2069), the Mongolian vowel
-- separator (U+180E), line and paragraph separators (U+2028, U+2029), and
-- invisible format characters that hide text or split and join words
-- (U+200B to U+200D, U+2060 to U+2065 with the invisible operators, the
-- deprecated format characters U+206A to U+206F, U+FEFF, and the tag
-- characters U+E0000 to U+E007F); also the combining grapheme joiner
-- (U+034F), the blank Hangul and Khmer fillers (U+115F, U+1160, U+17B4,
-- U+17B5, U+3164, U+FFA0) and the interlinear annotation characters
-- (U+FFF9 to U+FFFB).
local function multibyte(s)
  -- C1: 0xC2 0x80..0x9F; the soft hyphen: 0xC2 0xAD.
  s = s:gsub("\194([\128-\159\173])", function(b)
    return codepoint(b:byte())
  end)
  -- U+061C: 0xD8 0x9C.
  s = s:gsub("\216\156", codepoint(0x061C))
  -- U+034F (combining grapheme joiner): 0xCD 0x8F.
  s = s:gsub("\205\143", codepoint(0x034F))
  -- U+180E: 0xE1 0xA0 0x8E.
  s = s:gsub("\225\160\142", codepoint(0x180E))
  -- Blank fillers that render as nothing or as a blank: the Hangul
  -- fillers U+115F, U+1160 (0xE1 0x85 0x9F/0xA0), U+3164 (0xE3 0x85
  -- 0xA4), U+FFA0 (0xEF 0xBE 0xA0) and the Khmer inherent vowels U+17B4,
  -- U+17B5 (0xE1 0x9E 0xB4/0xB5).
  s = s:gsub("\225\133([\159\160])", function(b)
    return codepoint(0x1100 + 0x40 + (b:byte() - 0x80))
  end)
  s = s:gsub("\225\158([\180\181])", function(b)
    return codepoint(0x1780 + (b:byte() - 0x80))
  end)
  s = s:gsub("\227\133\164", codepoint(0x3164))
  s = s:gsub("\239\190\160", codepoint(0xFFA0))
  -- The interlinear annotation characters U+FFF9 to U+FFFB, which can
  -- hide the text between them: 0xEF 0xBF 0xB9..0xBB.
  s = s:gsub("\239\191([\185-\187])", function(b)
    return codepoint(0xFFC0 + (b:byte() - 0x80))
  end)
  -- U+2000..U+207F: 0xE2 0x80..0x81 xx.
  s = s:gsub("\226([\128\129])([\128-\191])", function(b2, b3)
    local cp = 0x2000 + (b2:byte() - 0x80) * 64 + (b3:byte() - 0x80)
    if
      (cp >= 0x200B and cp <= 0x200F)
      or (cp >= 0x2028 and cp <= 0x202E)
      or (cp >= 0x2060 and cp <= 0x206F)
    then
      return codepoint(cp)
    end
    return nil
  end)
  -- U+FEFF: 0xEF 0xBB 0xBF.
  s = s:gsub("\239\187\191", codepoint(0xFEFF))
  -- U+E0000..U+E007F: 0xF3 0xA0 0x80..0x81 xx.
  s = s:gsub("\243\160([\128\129])([\128-\191])", function(b3, b4)
    return codepoint(0xE0000 + (b3:byte() - 0x80) * 64 + (b4:byte() - 0x80))
  end)
  return s
end

-- Bytes that start something controls() changes.
local SUSPECT = "[%z\1-\8\10-\31\127\194\205\216\225\226\227\239\243]"

--- Control and invisible characters as symbols; `flat` also shows a CRLF
--- or LF as ⏎ and a tab as ␉. Markers already in `s` are left as they are.
local function controls(s, flat)
  if flat then
    s = s:gsub("\r\n", "\n")
    s = s:gsub("\t", TAB)
  end
  if not s:find(SUSPECT) then
    return s
  end
  s = s:gsub("\n", NEWLINE)
  s = s:gsub("[%z\1-\8\11-\31\127]", function(c)
    return picture(c:byte())
  end)
  return (multibyte(s))
end

--- This plugin's own markers, where `s` already holds them, as code points:
--- a literal "<U+hex>" gets its "<" escaped, then a literal ⏎ (U+23CE) or
--- Control Picture (U+2400 to U+2421: ␀ … ␟, ␡, ␉) shows as <U+…>.
local function markers(s)
  if not s:find("[<\226]") then
    return s
  end
  -- Either case: "<u+202e>" must not pass for an escape either.
  s = s:gsub("<([Uu]%+%x+>)", codepoint(0x3C) .. "%1")
  s = s:gsub("\226\143\142", codepoint(0x23CE))
  s = s:gsub("\226\144([\128-\161])", function(b)
    return codepoint(0x2400 + b:byte() - 0x80)
  end)
  return s
end

--- True when `s` holds a control character or one of the invisible or
--- direction-changing characters visible() shows. Tabs do not count, and
--- neither do marker symbols (which visible() also rewrites).
---@param s any
---@return boolean
function M.has_control(s)
  s = tostring(s)
  if not s:find(SUSPECT) then
    return false
  end
  return controls(s, false) ~= s
end

--- One buffer line with every control character shown as a symbol. A tab
--- stays a tab; a newline (which a buffer line cannot hold) shows as ⏎.
---@param s any
---@return string
function M.visible(s)
  s = tostring(s == nil and "" or s)
  return controls(markers(s), false)
end

--- A guard for a line that was made visible already, or is this plugin's
--- own text holding such parts: control characters still in it show as
--- symbols, markers are left alone. Running it twice changes nothing, so
--- unlike visible() it may follow another pass.
---@param s any
---@return string
function M.guard(s)
  return controls(tostring(s == nil and "" or s), false)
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
  s = controls(markers(s), true)
  if max and vim.fn.strchars(s) > max then
    local rest = vim.fn.strchars(s) - max
    s = vim.fn.strcharpart(s, 0, max) .. "… (" .. rest .. " more characters)"
  end
  return s
end

--- Raw text cut to at most `max` characters, ending with "… (N more
--- characters)" when cut. Not made visible: for text that a sink makes
--- visible itself (agentcode.pickers.select, notify), which must see the
--- raw value (see the top of this file).
---@param s any
---@param max integer
---@return string
function M.shorten(s, max)
  s = tostring(s == nil and "" or s)
  -- Counted here, not with strchars(): raw text may hold a NUL, which
  -- Vim's functions take for a Blob.
  local count, cut = 0, nil
  for start in s:gmatch("()[^\128-\191]") do
    count = count + 1
    if count == max + 1 then
      cut = start
    end
  end
  if cut then
    s = s:sub(1, cut - 1) .. "… (" .. (count - max) .. " more characters)"
  end
  return s
end

--- One-line text cut to at most `cells` screen cells, ending with
--- "… (N more characters)" when cut (or a bare "…" when even that does not
--- fit). For a line printed where the screen wraps it, such as the built-in
--- vim.ui.select's list: text that fits on one screen row cannot put other
--- text at the start of a row of its own (a fake choice), however it is
--- padded. `tail`, when given, replaces the words after a cut.
---@param s string one line (see one_line)
---@param cells integer
---@param tail string|nil
---@return string
function M.fit(s, cells, tail)
  local width = vim.fn.strdisplaywidth
  if cells < 1 then
    return ""
  end
  if width(s) <= cells then
    return s
  end
  local total = vim.fn.strchars(s)
  local function cut(k)
    return vim.fn.strcharpart(s, 0, k) .. (tail or ("… (" .. (total - k) .. " more characters)"))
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

-- ---------------------------------------------------------------------------
-- Notifications

--- True when vim.notify is Neovim's own, which echoes the message: one
--- longer than the message area brings up the press-enter prompt. A
--- plugin's vim.notify (a popup) gets the whole message as it is.
---@return boolean
function M.is_builtin_notify()
  local ok, info = pcall(debug.getinfo, vim.notify, "S")
  if not (ok and type(info) == "table" and type(info.source) == "string") then
    return false
  end
  return info.source:find("vim/_core/editor", 1, true) ~= nil
    or info.source:find("vim/_editor", 1, true) ~= nil
end

--- The screen cells a message can take without the press-enter prompt, or
--- nil when nothing needs fitting (no UI, or vim.notify is a plugin's).
---@return integer|nil
function M.echo_room()
  if not M.is_builtin_notify() or #vim.api.nvim_list_uis() == 0 then
    return nil
  end
  local rows = math.max(vim.o.cmdheight, 1)
  return math.max(vim.v.echospace, 1) + (rows - 1) * vim.o.columns
end

local HL = { [vim.log.levels.ERROR] = "ErrorMsg", [vim.log.levels.WARN] = "WarningMsg" }

--- A message longer than `room`, shown without the press-enter prompt.
--- Where Neovim can (`_truncate`, 0.12), the whole message goes into
--- :messages and the screen then shows it cut, the cut said in words.
--- Elsewhere only the cut message is shown, still saying it was cut.
local function notify_long(line, level, room)
  -- Highlighted rather than `err`: after an error message the next one
  -- does not replace it, and the prompt would come back.
  local ok = pcall(vim.api.nvim_echo, { { line, HL[level] } }, true, { _truncate = true })
  if not ok then
    vim.notify(M.fit(line, room), level)
    return
  end
  local shown = M.fit(line, room, "… (more in :messages)")
  -- Next tick: a second message in this one would scroll the first up and
  -- bring the prompt back.
  vim.schedule(function()
    if vim.api.nvim_get_mode().mode:sub(1, 1) == "c" then
      return
    end
    pcall(vim.api.nvim_echo, { { shown, HL[level] } }, false, {})
  end)
end

--- Shows a message, flattened to one line: `agentcode: <msg>`. With
--- Neovim's own vim.notify and a message longer than the screen allows,
--- the screen shows it cut (see notify_long) instead of asking to press
--- enter.
---@param msg any
---@param level integer|nil
function M.notify(msg, level)
  level = level or vim.log.levels.INFO
  local line = "agentcode: " .. M.one_line(msg)
  local room = M.echo_room()
  if room and vim.fn.strdisplaywidth(line) > room then
    return notify_long(line, level, room)
  end
  vim.notify(line, level)
end

--- Text for a statusline, winbar or tabline format string: one line, and
--- every `%` doubled so nothing in it reads as a format item.
---@param s any
---@return string
function M.statusline_escape(s)
  return (M.one_line(s):gsub("%%", "%%%%"))
end

return M
