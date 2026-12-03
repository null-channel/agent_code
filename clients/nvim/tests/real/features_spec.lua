-- End to end against the real binary: switching model and mode, file
-- mention and slash command completion, the usage window, :checkhealth.

local h = require("real.harness")
local t = require("helpers")

local api = vim.api

local function panel()
  return require("agentcode.ui.panel")
end

local function keys(s)
  return api.nvim_replace_termcodes(s, true, false, true)
end

h.test("model, mode and effort go through session/set_config", function(env)
  h.setup(env)
  local s = h.new_session()
  t.eq(s.state.session.config.model, "mock-small")

  vim.cmd("AgentCode model mock-large")
  h.wait(function()
    return s.state.session.config.model == "mock-large"
  end, "the model to change")
  t.eq(#t.notified("model set to Mock Large; takes effect from the next turn"), 1)

  local offered
  vim.ui.select = function(items, opts, on_choice)
    offered = { prompt = opts.prompt, items = {} }
    for _, item in ipairs(items) do
      offered.items[#offered.items + 1] = opts.format_item(item)
    end
    for _, item in ipairs(items) do
      if item.value == "plan" then
        return on_choice(item)
      end
    end
  end
  vim.cmd("AgentCode mode")
  h.wait(function()
    return s.state.session.config.permission_mode == "plan"
  end, "the mode to change")
  t.eq(offered.prompt, "agentcode: permission mode")
  t.eq(#offered.items, #s:capabilities().permission_modes, "exactly the modes offered")
  t.contains(offered.items[1], "ask")
  t.eq(#t.notified("permission mode set to plan; takes effect now"), 1)

  vim.cmd("AgentCode effort high")
  h.wait(function()
    return s.state.session.config.effort == "high"
  end, "the effort to change")

  -- A value the session does not offer is refused without a call.
  vim.cmd("AgentCode model gpt-imaginary")
  t.eq(#t.notified("gpt-imaginary is not a model this session offers"), 1)
  t.eq(s.state.session.config.model, "mock-large")

  -- Full access asks first.
  local asked
  vim.ui.select = function(items, opts, on_choice)
    if opts.prompt:find("full access", 1, true) then
      asked = true
      return on_choice("No")
    end
    for _, item in ipairs(items) do
      if item.value == "full_access" then
        return on_choice(item)
      end
    end
  end
  vim.cmd("AgentCode mode full_access")
  t.ok(asked, "full access asks")
  t.eq(s.state.session.config.permission_mode, "plan", "and nothing changed on No")

  -- Completion offers the session's values.
  t.eq(vim.fn.getcompletion("AgentCode model mock-", "cmdline"), { "mock-small", "mock-large" })
end)

-- Completion is typed into a second, embedded Neovim through its RPC
-- channel: there Insert mode waits for input in Neovim's own loop, as when a
-- person types, so the asynchronous `fs/search` answer can open the menu.

--- A second Neovim with a session open and its prompt window focused.
local function typing_editor(env)
  local other = h.spawn_nvim(env)
  h.remote(other, "require('agentcode').new()")
  h.remote_wait(
    other,
    "local s = require('agentcode').current(); return s ~= nil and s.state.sync == 'synced'",
    "the session in the other editor"
  )
  h.remote(other, "vim.api.nvim_set_current_win(require('agentcode.ui.panel').prompt_win)")
  return other
end

--- The words of the completion menu once it shows in the other editor.
local function menu_words(other)
  h.remote_wait(other, "return vim.fn.pumvisible() == 1", "the completion menu")
  return h.remote(
    other,
    [[
    local out = {}
    for _, item in ipairs(vim.fn.complete_info({ "items" }).items) do
      out[#out + 1] = item.word
    end
    return out
  ]]
  )
end

local PROMPT = "return vim.api.nvim_buf_get_lines(require('agentcode.ui.prompt').buf, 0, -1, false)"

h.test("@ completes project files and sends a file reference", function(env)
  h.setup(env)
  local other = typing_editor(env)
  vim.rpcrequest(other, "nvim_input", "iscript: plain<CR>Look at @cal")
  local words = menu_words(other)
  local index
  for i, w in ipairs(words) do
    if w == "@calc.lua" then
      index = i
    end
  end
  t.ok(index, "calc.lua is offered: " .. vim.inspect(words))
  vim.rpcrequest(other, "nvim_input", string.rep("<C-n>", index) .. "<C-y> please<Esc>")
  h.remote_wait(
    other,
    "return vim.fn.mode() == 'n' and #require('agentcode.ui.prompt').attachments == 1",
    "the file reference"
  )
  t.eq(h.remote(other, PROMPT), { "script: plain", "Look at @calc.lua please" })
  t.contains(h.remote(other, "return require('agentcode.ui.prompt').winbar()"), "+@calc.lua")
  -- Sent: the reference goes as a `file` block, not the file's text.
  h.remote(other, "require('agentcode.ui.prompt').send()")
  h.remote_wait(
    other,
    "local s = require('agentcode').current(); return #s.state.turns == 1 and s.state.session.status == 'idle'",
    "the turn"
  )
  local content = h.remote(
    other,
    [[
    local s = require('agentcode').current()
    return s.state:turn_items(s.state.turns[1].id)[1].content
  ]]
  )
  t.eq(content[1], { type = "file", path = "calc.lua" })
  t.eq(content[2], { type = "text", text = "script: plain\nLook at @calc.lua please" })
  t.eq(h.remote(other, "return #require('agentcode.ui.prompt').attachments"), 0)
end)

h.test("a mention deleted from the prompt is not sent", function(env)
  h.setup(env)
  local s = h.new_session()
  local prompt = require("agentcode.ui.prompt")
  prompt.add_mention("calc.lua")
  vim.api.nvim_buf_set_lines(prompt.buf, 0, -1, false, { "script: plain", "never mind" })
  prompt.send()
  h.wait_idle(s)
  local content = s.state:turn_items(s.state.turns[1].id)[1].content
  t.eq(#content, 1)
  t.eq(content[1].type, "text")
end)

h.test("/ completes the agent's slash commands at the start of the prompt", function(env)
  h.setup(env)
  local other = typing_editor(env)
  vim.rpcrequest(other, "nvim_input", "i/com")
  t.eq(menu_words(other), { "/compact" })
  vim.rpcrequest(other, "nvim_input", "<C-n><C-y><Esc>")
  h.remote_wait(other, "return vim.fn.mode() == 'n'", "normal mode")
  t.eq(h.remote(other, PROMPT), { "/compact" })
end)

h.test("the usage window shows the six numbers and drills into turns", function(env)
  local ac = h.setup(env)
  local s = h.new_session()
  ac.ask("script: usage\nCount things")
  h.wait_idle(s)
  vim.cmd("AgentCode usage")
  local usage = require("agentcode.ui.usage")
  h.wait(function()
    return usage.text():find("By project", 1, true) ~= nil
  end, "the usage window")
  local text = usage.text()
  for _, label in ipairs({
    "Tokens in / out",
    "Cost",
    "Time",
    "Turns and tool calls",
    "Changes",
    "Context",
  }) do
    t.contains(text, label)
  end
  t.contains(text, "## This session")
  t.contains(text, "## By day")
  t.contains(text, "## By agent")
  t.contains(text, "## By model")
  t.contains(text, "cost: reported")
  t.contains(text, "1 turn")
  -- Drill into the agent row.
  local lines = api.nvim_buf_get_lines(usage.buf, 0, -1, false)
  local row
  for i, l in ipairs(lines) do
    if l:match("^  mock ") and i > 1 and (lines[i - 1] or ""):find("Agent", 1, true) then
      row = i
    end
  end
  t.ok(row, "an agent row:\n" .. text)
  api.nvim_set_current_win(vim.fn.bufwinid(usage.buf))
  api.nvim_win_set_cursor(0, { row, 0 })
  api.nvim_feedkeys(keys("<CR>"), "tx", false)
  h.wait(function()
    return usage.text():find("Started", 1, true) ~= nil
  end, "the turns")
  t.contains(usage.text(), "# Usage: agent")
  api.nvim_feedkeys("-", "tx", false)
  h.wait(function()
    return usage.text():find("By project", 1, true) ~= nil
  end, "back to the summary")
  api.nvim_feedkeys("q", "tx", false)
  t.eq(vim.fn.bufwinid(usage.buf), -1, "closed")
end)

h.test(":checkhealth reports the binary, the server and the agents", function(env)
  h.setup(env)
  -- Before any server runs: the binary is found and no server answers.
  vim.cmd("checkhealth agentcode")
  local text = table.concat(api.nvim_buf_get_lines(0, 0, -1, false), "\n")
  t.contains(text, "agentcode: Neovim")
  t.contains(text, "/bin/agentcode: agentcode ")
  t.contains(text, "no server answers")
  t.eq(h.server_pid(env), nil, "checkhealth started no server")
  vim.cmd("bwipeout!")

  h.new_session()
  vim.cmd("checkhealth agentcode")
  text = table.concat(api.nvim_buf_get_lines(0, 0, -1, false), "\n")
  t.contains(text, "this Neovim is connected")
  t.contains(text, "protocol 1")
  t.contains(text, "Mock (mock): available")
  vim.cmd("bwipeout!")
end)

h.test("a session title with a newline: the views and the picker still draw", function(env)
  h.setup(env)
  local s = h.new_session()
  require("agentcode").ask("hello")
  h.wait_idle(s, 1)
  local done
  require("agentcode.client").call(
    "session/update",
    { session_id = s.id, title = "two\nlines" },
    function(err, r)
      done = err or r
    end
  )
  h.wait(function()
    return done ~= nil and s.state.session.title == "two\nlines"
  end, "the new title")
  t.contains(h.buffer_text(s), "# two lines")
  vim.cmd("AgentCode usage")
  h.wait(function()
    return require("agentcode.ui.usage").text():find("By model", 1, true) ~= nil
  end, "the usage window")
  t.contains(require("agentcode.ui.usage").text(), "## This session: two lines")
  local shown
  vim.ui.select = function(items, opts)
    shown = opts.format_item(items[1])
  end
  vim.cmd("AgentCode sessions")
  h.wait(function()
    return shown ~= nil
  end, "the session picker")
  t.contains(shown, "two lines")
  t.eq(#t.notified("newlines"), 0)
end)
