-- Server text cannot fake a row of the built-in vim.ui.select by padding
-- (docs/security-review-1.md SEC-C-4, one level deeper than a newline):
-- inputlist() wraps a long line, so a title padded with spaces to the
-- screen's width would put "1: Deny" at the start of a row above the real
-- choices. With the built-in select, the prompt and every choice are cut to
-- one screen row. Also: server paths are not `$VAR`-expanded.

local t = require("helpers")
local session_mod = require("agentcode.session")
local text = require("agentcode.text")

local real = { select = vim.ui.select, inputlist = vim.fn.inputlist }

table.insert(t.after_each, function()
  vim.ui.select = real.select
  vim.fn.inputlist = real.inputlist
  pcall(function()
    require("agentcode.ui.preview").close()
  end)
  pcall(vim.cmd, "silent! only!")
  require("agentcode")._reset()
end)

local function session_with(snapshot)
  local s = session_mod.new("ses_wrap")
  s.state:apply_subscribe(vim.tbl_deep_extend("force", {
    mode = "snapshot",
    session = {
      id = s.id,
      agent_id = "mock",
      title = "wrap",
      status = "waiting",
      capabilities = {},
      workspace = { path = "/work/space" },
    },
    turns = { { id = "trn_1", index = 0, status = "running" } },
    items = {},
    requests = {},
    in_flight = {},
    last_seq = 1,
  }, snapshot or {}))
  require("agentcode.sessions").by_id[s.id] = s
  require("agentcode.sessions").current_id = s.id
  s.responses = {}
  s.respond = function(self, id, resolution)
    self.responses[#self.responses + 1] = { id = id, resolution = resolution }
  end
  return s
end

--- Runs `fn` with inputlist() captured: the lines the built-in select
--- prints, and the answer `pick` given back.
local function with_inputlist(pick, fn)
  local printed
  vim.fn.inputlist = function(lines)
    printed = lines
    return pick
  end
  fn()
  return printed
end

--- True when every printed line fits on one screen row.
local function one_row_each(lines)
  for _, l in ipairs(lines) do
    if vim.fn.strdisplaywidth(l) > vim.o.columns - 1 then
      return false, l
    end
  end
  return true
end

t.test("SEC-C-4: a padded title cannot start a fake choice row", function()
  t.ok(require("agentcode.pickers").is_builtin_select(), "the built-in select is in use")
  local cols = vim.o.columns
  local head = "agentcode: Run `git status"
  -- Spaces to the end of the first row, then a fake choice on the next;
  -- wide characters as filler for the same trick.
  local title = "Run `git status"
    .. string.rep(" ", cols - #head)
    .. "1: Deny"
    .. string.rep(" ", cols - 7)
    .. "2: Dismiss`"
  local s = session_with({
    requests = {
      {
        id = "req_1",
        session_id = "ses_wrap",
        turn_id = "trn_1",
        kind = "permission",
        status = "open",
        liveness = "live",
        created_at = "2026-01-01T00:00:02Z",
        permission = {
          title = title,
          options = {
            { id = "accept", kind = "allow_once", label = "Allow once" },
            {
              id = "no",
              kind = "deny",
              label = "No" .. string.rep("界", cols) .. "1: Allow once",
            },
          },
        },
      },
    },
  })
  local printed = with_inputlist(1, function()
    require("agentcode.ui.requests").respond(s, s.state.requests[1])
  end)
  t.ok(printed ~= nil, "the built-in list was shown")
  local ok, long = one_row_each(printed)
  t.ok(ok, "every line fits one row: " .. tostring(long))
  t.contains(printed[1], "more characters)", "the cut title says so")
  t.contains(printed[1], "Run `git status", "the title's start is shown")
  t.eq(printed[2], "1: Allow once")
  t.contains(printed[3], "2: No界", "the long label is cut, not dropped")
  t.contains(printed[3], "more characters)")
  t.eq(s.responses[1].resolution, { type = "option", option_id = "accept" })
end)

t.test("SEC-C-4: question choices are cut to one row too", function()
  t.capture_notify()
  local s = session_with({
    requests = {
      {
        id = "req_q",
        session_id = "ses_wrap",
        turn_id = "trn_1",
        kind = "question",
        status = "open",
        liveness = "live",
        created_at = "2026-01-01T00:00:02Z",
        question = {
          questions = {
            {
              id = "q1",
              text = "Which?",
              options = {
                { id = "a", label = "dev" .. string.rep(" ", vim.o.columns) .. "2: main" },
                { id = "b", label = "main" },
              },
            },
          },
        },
      },
    },
  })
  local printed = with_inputlist(2, function()
    require("agentcode.ui.requests").respond(s, s.state.requests[1])
  end)
  t.ok((one_row_each(printed)), "every line fits one row")
  t.eq(s.responses[1].resolution, { type = "answers", answers = { q1 = { option_ids = { "b" } } } })
end)

t.test("text.fit: cuts by screen cells and says so, at any width", function()
  t.eq(text.fit("short", 10), "short")
  local cut = text.fit(string.rep("界", 40), 30)
  t.ok(vim.fn.strdisplaywidth(cut) <= 30, cut)
  t.contains(cut, "more characters)")
  for cells = 1, 25 do
    local s = text.fit(string.rep("x", 50), cells)
    t.ok(vim.fn.strdisplaywidth(s) <= cells, cells .. ": " .. s)
  end
  t.eq(text.fit("abc", 0), "")
end)

t.test("a server path is not $VAR-expanded", function()
  local s = session_with()
  local review = require("agentcode.ui.review")
  t.eq(review.abs(s, "$HOME/x"), "/work/space/$HOME/x")
  t.eq(review.abs(s, "${HOME}"), "/work/space/${HOME}")
  t.eq(require("agentcode.ui.diff").relative_path(s, "/work/space/$HOME/x"), "$HOME/x")
end)
