-- The help file: it builds tags, its own links resolve, and every
-- subcommand and key is documented.

local t = require("helpers")

local doc = t.plugin_dir .. "/doc/agentcode.txt"

local function tags()
  local dir = vim.fn.tempname()
  vim.fn.mkdir(dir, "p")
  vim.fn.writefile(vim.fn.readfile(doc), dir .. "/agentcode.txt")
  vim.cmd("helptags " .. vim.fn.fnameescape(dir))
  local out = {}
  for _, line in ipairs(vim.fn.readfile(dir .. "/tags")) do
    out[line:match("^([^\t]+)")] = true
  end
  vim.fn.delete(dir, "rf")
  return out
end

t.test("docs: the help file builds tags and its links resolve", function()
  local have = tags()
  local text = table.concat(vim.fn.readfile(doc), "\n")
  for link in text:gmatch("|([^|%s]+)|") do
    if link:find("agentcode", 1, true) or link:find("AgentCode", 1, true) then
      t.ok(have[link], "a tag for |" .. link .. "|")
    end
  end
end)

t.test("docs: every subcommand and key is documented", function()
  local have = tags()
  for name in pairs(require("agentcode.commands").subcommands) do
    t.ok(have[":AgentCode-" .. name], "help for :AgentCode " .. name)
  end
  local text = table.concat(vim.fn.readfile(doc), "\n")
  for name in pairs(require("agentcode.config").defaults.keys) do
    t.contains(text, "`" .. name .. "`", "help for the key " .. name)
  end
  for _, event in ipairs({
    "AgentCodeTurnStarted",
    "AgentCodeTurnCompleted",
    "AgentCodeRequestOpened",
    "AgentCodeFilesChanged",
  }) do
    t.ok(have[event], "help for " .. event)
  end
end)
