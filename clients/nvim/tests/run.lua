-- Runs the agentcode.nvim test suite in headless Neovim:
--   nvim --headless -u NONE -l clients/nvim/tests/run.lua [--real] [filter]
-- Without --real: the unit and replayer suite (tests/*_spec.lua). With
-- --real: the end-to-end suite against the real binary
-- (tests/real/*_spec.lua). `filter` keeps only tests whose name or file
-- contains it. Exits 1 when any test fails.

local tests_dir = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h")
local plugin_dir = vim.fn.fnamemodify(tests_dir, ":h")
vim.opt.runtimepath:prepend(plugin_dir)
package.path = tests_dir .. "/?.lua;" .. package.path

vim.o.swapfile = false
vim.o.shadafile = "NONE"
-- Leave 'columns' and 'lines' alone: changing them without a UI trips an
-- assertion in Neovim's grid code (seen on 0.12.6 debug builds).

vim.cmd.runtime("plugin/agentcode.lua")

local t = require("helpers")

local args = vim.deepcopy(arg)
local real = false
if args[1] == "--real" then
  real = true
  table.remove(args, 1)
end

local dir = real and (tests_dir .. "/real") or tests_dir
local files = vim.fn.glob(dir .. "/*_spec.lua", false, true)
table.sort(files)
for _, file in ipairs(files) do
  t.current_file = vim.fn.fnamemodify(file, ":t")
  dofile(file)
end

local failures = t.run(args[1])
-- Quit through Neovim, not os.exit(), which skips its cleanup and leaves the
-- server socket of this instance behind in $XDG_RUNTIME_DIR.
vim.cmd(failures > 0 and "cquit 1" or "qall!")
