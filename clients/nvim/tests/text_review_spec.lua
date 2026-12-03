-- agentcode.text after review: more blank and hiding characters are
-- visible, a lower-case "<u+...>" cannot pass for an escape, and a failing
-- User autocommand is reported through the plugin's notify (one line, no
-- press-enter prompt).

local t = require("helpers")
local text = require("agentcode.text")

t.test("text: blank fillers, the grapheme joiner and annotations are visible", function()
  local cases = {
    { "\205\143", "<U+034F>" },
    { "\225\133\159", "<U+115F>" },
    { "\225\133\160", "<U+1160>" },
    { "\225\158\180", "<U+17B4>" },
    { "\225\158\181", "<U+17B5>" },
    { "\227\133\164", "<U+3164>" },
    { "\239\190\160", "<U+FFA0>" },
    { "\239\191\185", "<U+FFF9>" },
    { "\239\191\186", "<U+FFFA>" },
    { "\239\191\187", "<U+FFFB>" },
  }
  for _, c in ipairs(cases) do
    t.eq(text.visible("a" .. c[1] .. "b"), "a" .. c[2] .. "b", c[2])
    t.eq(text.one_line("a" .. c[1] .. "b"), "a" .. c[2] .. "b", c[2] .. " on one line")
    t.eq(text.has_control("a" .. c[1] .. "b"), true, c[2] .. " is hidden text")
  end
  -- Visible neighbours and ordinary text in those scripts stay as they are:
  -- U+034E, U+1161 (Hangul vowel), U+17B6 (Khmer sign), U+3163, U+3165,
  -- U+FFA1 (halfwidth Hangul), U+FFFC (object replacement), and Korean.
  for _, s in ipairs({
    "\205\142",
    "\225\133\161",
    "\225\158\182",
    "\227\133\163",
    "\227\133\165",
    "\239\190\161",
    "\239\191\188",
    "한국어",
  }) do
    t.eq(text.visible(s), s, "left alone: " .. vim.inspect(s))
    t.eq(text.has_control(s), false, "not hidden: " .. vim.inspect(s))
  end
end)

t.test("text: a lower-case code point form cannot pass for an escape", function()
  t.eq(text.visible("<u+202e>"), "<U+003C>u+202e>")
  t.eq(text.one_line("<u+E0001>"), "<U+003C>u+E0001>")
  -- Still not an escape's form: left alone.
  t.eq(text.visible("<u+> <u+zz>"), "<u+> <u+zz>")
end)

t.test("events: a failing User autocommand is reported on one line", function()
  t.capture_notify()
  -- Neovim reports most autocommand errors itself; stand in for one it
  -- passes back.
  local real = vim.api.nvim_exec_autocmds
  vim.api.nvim_exec_autocmds = function()
    error("first line\nsecond line")
  end
  local ok, err = pcall(require("agentcode.events").fire, "ReviewFail", {})
  vim.api.nvim_exec_autocmds = real
  t.ok(ok, tostring(err))
  local n = t.notified("autocommand failed")
  t.eq(#n, 1)
  t.ok(not n[1].msg:find("\n", 1, true), "one line")
  t.contains(n[1].msg, "agentcode: a User AgentCodeReviewFail autocommand failed")
  t.contains(n[1].msg, "first line⏎second line")
  t.ok(not n[1].msg:find("agentcode: agentcode:", 1, true), "the prefix once")
end)
