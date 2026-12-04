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

-- The unit suite runs no real `agentcode`. A test that leaves the bridge
-- command at its default (`agentcode connect --stdio`) would otherwise, once
-- the program is installed, start the person's own server in their own
-- directories. So this Neovim gets directories of its own, and a stand-in
-- `agentcode` first on PATH that only fails, as a program that is not
-- installed does. (The end-to-end suite names its binary and makes its own
-- directories for every test: see real/harness.lua.)
local sandbox
if not real then
  sandbox = vim.fn.tempname()
  local function dir(name, mode)
    local path = sandbox .. "/" .. name
    vim.fn.mkdir(path, "p", mode or tonumber("755", 8))
    return path
  end
  vim.env.HOME = dir("home")
  vim.env.XDG_CONFIG_HOME = dir("config")
  vim.env.XDG_DATA_HOME = dir("data")
  vim.env.XDG_STATE_HOME = dir("state")
  vim.env.XDG_CACHE_HOME = dir("cache")
  vim.env.XDG_RUNTIME_DIR = dir("run", tonumber("700", 8))
  local stand_in = dir("bin") .. "/agentcode"
  vim.fn.writefile({
    "#!/bin/sh",
    'echo "the unit suite does not run agentcode" >&2',
    "exit 127",
  }, stand_in)
  vim.fn.setfperm(stand_in, "rwxr-xr-x")
  vim.env.PATH = sandbox .. "/bin:" .. (vim.env.PATH or "")
end

local dir = real and (tests_dir .. "/real") or tests_dir
local files = vim.fn.glob(dir .. "/*_spec.lua", false, true)
table.sort(files)
for _, file in ipairs(files) do
  t.current_file = vim.fn.fnamemodify(file, ":t")
  dofile(file)
end

local failures = t.run(args[1])
if sandbox then
  vim.fn.delete(sandbox, "rf")
end
-- Quit through Neovim, not os.exit(), which skips its cleanup and leaves the
-- server socket of this instance behind in $XDG_RUNTIME_DIR.
vim.cmd(failures > 0 and "cquit 1" or "qall!")
