-- End to end against the real binary on a real git repository: the files a
-- turn changed in the quickfix list, buffers reloaded (or marked when they
-- have unsaved changes), the diff view and revert.
--
-- The mock agent does not write files, so each turn waits on a permission
-- request while the test changes a file, the way an agent would; the turn's
-- checkpoints before and after then differ.

local h = require("real.harness")
local t = require("helpers")

local api = vim.api

--- Runs a turn that changes files: `change()` runs while the turn waits.
local function turn_changing(s, n, change)
  require("agentcode").ask("script: permission\nchange things " .. n)
  h.wait(function()
    return #s.state:open_requests() == 1
  end, "turn " .. n .. " to wait")
  change()
  s:respond(s.state:open_requests()[1].id, { type = "option", option_id = "allow" })
  h.wait_idle(s, n)
end

local function diff_windows()
  local out = {}
  for _, win in ipairs(api.nvim_tabpage_list_wins(0)) do
    if vim.wo[win].diff then
      out[#out + 1] = win
    end
  end
  return out
end

local function lines_of(win)
  return api.nvim_buf_get_lines(api.nvim_win_get_buf(win), 0, -1, false)
end

h.test("review: quickfix, reload, diff and revert on a git repository", function(env)
  h.setup(env)
  local calc = env.project .. "/calc.lua"
  local readme = env.project .. "/README.md"
  local original_calc = vim.fn.readfile(calc)
  local original_readme = vim.fn.readfile(readme)
  vim.cmd.edit(calc)
  local calc_buf = api.nvim_get_current_buf()
  local s = h.new_session()
  local changed = {}
  api.nvim_create_autocmd("User", {
    pattern = "AgentCodeFilesChanged",
    callback = function(ev)
      changed[#changed + 1] = ev.data
    end,
  })

  -- Turn 1 adds a line to calc.lua, which is open and unmodified.
  local new_calc = vim.deepcopy(original_calc)
  table.insert(new_calc, 3, "-- adds two numbers")
  turn_changing(s, 1, function()
    vim.fn.writefile(new_calc, calc)
  end)
  t.eq(s.state.turns[1].usage.changes.files, 1)
  h.wait(function()
    return #changed == 1
  end, "AgentCodeFilesChanged")
  t.eq(changed[1].session_id, s.id)
  t.eq(changed[1].turn_id, s.state.turns[1].id)
  t.eq(changed[1].files[1].path, "calc.lua")
  local qf = vim.fn.getqflist({ items = 0, title = 0 })
  t.contains(qf.title, "Turn 1 changed 1 file (+1 -0)")
  t.eq(#qf.items, 1)
  t.eq(vim.fn.fnamemodify(api.nvim_buf_get_name(qf.items[1].bufnr), ":t"), "calc.lua")
  t.eq(qf.items[1].lnum, 3, "the first changed line")
  t.eq(qf.items[1].text, "modified +1 -0")
  t.eq(api.nvim_buf_get_lines(calc_buf, 0, -1, false), new_calc, "the open buffer was reloaded")

  -- Turn 2 changes README.md while its buffer has unsaved changes.
  vim.cmd.edit(readme)
  local readme_buf = api.nvim_get_current_buf()
  api.nvim_buf_set_lines(readme_buf, -1, -1, false, { "an unsaved note" })
  local agent_readme = vim.deepcopy(original_readme)
  agent_readme[#agent_readme + 1] = "Written by the agent."
  turn_changing(s, 2, function()
    vim.fn.writefile(agent_readme, readme)
  end)
  h.wait(function()
    return #changed == 2
  end, "the second AgentCodeFilesChanged")
  t.ok(vim.b[readme_buf].agentcode_changed_on_disk ~= nil, "the unsaved buffer is marked")
  t.eq(
    api.nvim_buf_get_lines(readme_buf, -1 - 1, -1, false),
    { "an unsaved note" },
    "and not reloaded"
  )
  t.ok(#t.notified("unsaved changes and changed on disk") >= 1, "the user is told")

  -- --disk compares the unsaved buffer with the file.
  local diffed
  require("agentcode").diff({ disk = true }, function(err)
    diffed = err or true
  end)
  t.eq(diffed, true)
  local wins = diff_windows()
  t.eq(#wins, 2, "two windows in diff mode")
  t.eq(lines_of(wins[1]), agent_readme, "the file on disk on the left")
  t.eq(api.nvim_win_get_buf(wins[2]), readme_buf, "the buffer on the right")
  vim.cmd("tabclose")
  -- Throw the unsaved change away so the revert can reload it.
  api.nvim_buf_call(readme_buf, function()
    vim.cmd("edit!")
  end)

  -- :AgentCode diff on calc.lua: before turn 1 on the left, the file on the right.
  vim.cmd.edit(calc)
  diffed = nil
  vim.cmd("AgentCode diff")
  h.wait(function()
    return #diff_windows() == 2
  end, "the diff view")
  wins = diff_windows()
  t.eq(lines_of(wins[1]), original_calc, "the checkpoint before turn 1")
  t.eq(lines_of(wins[2]), new_calc, "the working file")
  t.eq(vim.bo[api.nvim_win_get_buf(wins[1])].modifiable, false, "the checkpoint side is read-only")
  t.eq(api.nvim_win_get_buf(wins[2]), calc_buf, "the right side is the real buffer")
  -- :diffget in the working file takes the hunk back.
  api.nvim_set_current_win(wins[2])
  api.nvim_win_set_cursor(wins[2], { 3, 0 })
  vim.cmd("diffget")
  t.eq(api.nvim_buf_get_lines(calc_buf, 0, -1, false), original_calc, "diffget reverts the hunk")
  vim.cmd("silent! undo")
  vim.cmd("tabclose")

  -- With a turn: that turn's change, both sides read-only, whatever the
  -- working file holds now.
  vim.fn.writefile(vim.list_extend(vim.deepcopy(new_calc), { "-- later" }), calc)
  vim.cmd("AgentCode diff 1")
  h.wait(function()
    return #diff_windows() == 2
  end, "the turn's diff view")
  wins = diff_windows()
  t.eq(lines_of(wins[1]), original_calc)
  t.eq(lines_of(wins[2]), new_calc)
  t.eq(vim.bo[api.nvim_win_get_buf(wins[2])].buftype, "nofile", "the after side is a scratch")
  vim.cmd("tabclose")
  vim.fn.writefile(new_calc, calc)
  require("agentcode.reload").reload_buffer(calc_buf)

  -- --session: since the session began.
  vim.cmd("AgentCode diff --session")
  h.wait(function()
    return #diff_windows() == 2
  end, "the session diff view")
  t.eq(lines_of(diff_windows()[1]), original_calc)
  vim.cmd("tabclose")

  -- Revert to before turn 2: shows the files, asks, then restores and
  -- rewinds the conversation.
  local prompts = {}
  vim.ui.select = function(items, opts, on_choice)
    prompts[#prompts + 1] = opts.prompt
    for _, item in ipairs(items) do
      if type(item) == "table" and item.files_only == false then
        return on_choice(item)
      end
    end
    on_choice(nil)
  end
  local reverted
  require("agentcode").revert("2", function(err, result)
    reverted = err or result
  end)
  h.wait(function()
    return reverted ~= nil
  end, "the revert")
  t.contains(prompts[1], "revert to before Turn 2?")
  t.contains(prompts[1], "1 file will change: README.md (undoing +1 -0)")
  t.eq(reverted.conversation_rewound, true)
  t.eq(reverted.files, { "README.md" })
  t.eq(vim.fn.readfile(readme), original_readme, "README.md restored")
  t.eq(vim.fn.readfile(calc), new_calc, "calc.lua keeps turn 1's change")
  t.eq(api.nvim_buf_get_lines(readme_buf, 0, -1, false), original_readme, "its buffer reloaded")
  t.ok(#t.notified("the conversation was rewound too") == 1, "says the conversation was rewound")
  h.wait(function()
    return s.state.turns[2].rewound_at ~= nil
  end, "turn 2 to show as undone")
  t.contains(h.buffer_text(s), "## Turn 2 · undone")
end)

h.test("review: revert files only keeps the conversation", function(env)
  h.setup(env)
  local calc = env.project .. "/calc.lua"
  local original = vim.fn.readfile(calc)
  local s = h.new_session()
  turn_changing(s, 1, function()
    vim.fn.writefile({ "return {}" }, calc)
  end)
  vim.ui.select = function(items, _, on_choice)
    for _, item in ipairs(items) do
      if type(item) == "table" and item.files_only == true then
        return on_choice(item)
      end
    end
  end
  local reverted
  require("agentcode").revert("1", function(err, result)
    reverted = err or result
  end)
  h.wait(function()
    return reverted ~= nil
  end, "the revert")
  t.eq(reverted.conversation_rewound, false)
  t.eq(vim.fn.readfile(calc), original)
  t.ok(#t.notified("the conversation was not rewound") >= 1)
  t.eq(s.state.turns[1].rewound_at, nil)
end)

h.test("review: diff of a file the turn added and one it deleted", function(env)
  h.setup(env)
  local s = h.new_session()
  local readme = env.project .. "/README.md"
  local original_readme = vim.fn.readfile(readme)
  turn_changing(s, 1, function()
    vim.fn.writefile({ "new file", "line 2" }, env.project .. "/new.txt")
    vim.fn.delete(readme)
  end)

  -- The added file: nothing before the turn, nothing at the session's start.
  vim.cmd.edit(env.project .. "/new.txt")
  vim.cmd("AgentCode diff 1")
  h.wait(function()
    return #diff_windows() == 2
  end, "the added file's turn diff")
  local wins = diff_windows()
  t.eq(lines_of(wins[1]), { "" })
  t.eq(lines_of(wins[2]), { "new file", "line 2" })
  vim.cmd("tabclose")
  local opened
  require("agentcode").diff({ since_start = true }, function(err)
    opened = err or true
  end)
  h.wait(function()
    return opened ~= nil
  end, "the added file's session diff")
  t.eq(opened, true)
  t.eq(lines_of(diff_windows()[1]), { "" })
  vim.cmd("tabclose")

  -- The deleted file, chosen from the turn's files: there is nothing to
  -- read after the turn, and the view still shows what it held before.
  vim.cmd("enew")
  vim.ui.select = function(items, _, on_choice)
    for _, item in ipairs(items) do
      if item.path == "README.md" then
        return on_choice(item)
      end
    end
  end
  opened = nil
  require("agentcode").diff({ turn = "1" }, function(err)
    opened = err or true
  end)
  h.wait(function()
    return opened ~= nil
  end, "the deleted file's turn diff")
  t.eq(opened, true)
  wins = diff_windows()
  t.eq(lines_of(wins[1]), original_readme)
  t.eq(lines_of(wins[2]), { "" })
  vim.cmd("tabclose")
end)

h.test("review: diff and undo of a file with CRLF line ends", function(env)
  h.setup(env)
  local path = env.project .. "/dos.txt"
  local crlf = { "one\r", "two\r", "three\r", "" }
  vim.fn.writefile(crlf, path, "b")
  h.git(env, { "add", "dos.txt" })
  h.git(env, { "commit", "-q", "-m", "a CRLF file" })
  local s = h.new_session()
  turn_changing(s, 1, function()
    vim.fn.writefile({ "one\r", "TWO\r", "three\r", "four\r", "" }, path, "b")
  end)
  vim.cmd.edit(path)
  t.eq(vim.bo.fileformat, "dos", "Neovim reads it as a dos file")
  -- Before the turn | the working file.
  vim.cmd("AgentCode diff")
  h.wait(function()
    return #diff_windows() == 2
  end, "the diff view of the CRLF file")
  local wins = diff_windows()
  t.eq(lines_of(wins[1]), { "one", "two", "three" }, "the checkpoint before the turn")
  t.eq(lines_of(wins[2]), { "one", "TWO", "three", "four" })
  vim.cmd("tabclose")
  -- The turn's own change: both sides from the server.
  vim.cmd("AgentCode diff 1")
  h.wait(function()
    return #diff_windows() == 2
  end, "the turn's diff view of the CRLF file")
  wins = diff_windows()
  t.eq(lines_of(wins[1]), { "one", "two", "three" })
  t.eq(lines_of(wins[2]), { "one", "TWO", "three", "four" })
  vim.cmd("tabclose")
  t.eq(#t.notified("does not fit"), 0, "no failure to undo the diff")
end)

h.test("review: a revert that deletes files open in buffers marks the buffers", function(env)
  h.setup(env)
  local s = h.new_session()
  local added = env.project .. "/added.lua"
  local other = env.project .. "/other.lua"
  local reviewed = false
  api.nvim_create_autocmd("User", {
    pattern = "AgentCodeFilesChanged",
    once = true,
    callback = function()
      reviewed = true
    end,
  })
  turn_changing(s, 1, function()
    vim.fn.writefile({ "return 1" }, added)
    vim.fn.writefile({ "return 2" }, other)
  end)
  h.wait(function()
    return reviewed
  end, "the turn's review")
  -- One buffer with unsaved changes, one without.
  vim.cmd.edit(other)
  local other_buf = api.nvim_get_current_buf()
  vim.cmd.edit(added)
  local buf = api.nvim_get_current_buf()
  api.nvim_buf_set_lines(buf, -1, -1, false, { "-- an unsaved note" })
  t.eq(vim.b[buf].agentcode_changed_on_disk, nil, "not marked before the revert")
  vim.ui.select = function(items, _, on_choice)
    for _, item in ipairs(items) do
      if type(item) == "table" and item.files_only == true then
        return on_choice(item)
      end
    end
  end
  local reverted
  require("agentcode").revert("1", function(err, result)
    reverted = err or result
  end)
  h.wait(function()
    return reverted ~= nil
  end, "the revert")
  t.eq(reverted.files, { "added.lua", "other.lua" })
  t.eq(vim.fn.filereadable(added), 0, "the revert deleted the file")
  t.eq(
    api.nvim_buf_get_lines(buf, 0, -1, false),
    { "return 1", "-- an unsaved note" },
    "the unsaved text is kept"
  )
  t.contains(tostring(vim.b[buf].agentcode_changed_on_disk), "deleted", "the buffer is marked")
  t.contains(
    tostring(vim.b[other_buf].agentcode_changed_on_disk),
    "deleted",
    "the unmodified buffer is marked too, not silently stale"
  )
  t.eq(api.nvim_buf_get_lines(other_buf, 0, -1, false), { "return 2" })
  local told = t.notified("were deleted on disk")
  t.eq(#told, 1, "the user is told once")
  t.contains(told[1].msg, "added.lua")
  t.contains(told[1].msg, "other.lua")
  -- Writing the buffer puts the file back and clears the mark.
  api.nvim_buf_call(buf, function()
    vim.cmd("silent write")
  end)
  t.eq(vim.b[buf].agentcode_changed_on_disk, nil, "writing clears the mark")
end)

h.test("review: reverting across a branch switch warns before restoring", function(env)
  h.setup(env)
  local s = h.new_session()
  turn_changing(s, 1, function()
    h.git(env, { "switch", "-c", "feature" })
    vim.fn.writefile({ "changed" }, env.project .. "/README.md")
  end)
  local prompt
  vim.ui.select = function(_, opts, on_choice)
    prompt = opts.prompt
    on_choice(nil)
  end
  require("agentcode").revert("1")
  h.wait(function()
    return prompt ~= nil
  end, "the revert warning")
  t.contains(prompt, "branch switch from main to feature")
  t.contains(prompt, "1 file will change")
  t.eq(vim.fn.readfile(env.project .. "/README.md"), { "changed" })
end)
