-- Smoke test for clients/nvim, run by `just check-nvim`:
--   nvim --headless -u NONE -l scripts/nvim-smoke.lua <path to clients/nvim>
-- Loads the plugin and calls setup(). Exits non-zero on any error.
-- The real test suite belongs to the plugin's owners (clients/nvim/tests/).
local plugin_dir = assert(arg[1], "usage: nvim -l nvim-smoke.lua <clients/nvim>")
vim.opt.runtimepath:prepend(plugin_dir)

local ok, err = pcall(function()
  vim.cmd.runtime("plugin/agentcode.lua")
  require("agentcode").setup({})
end)

if not ok then
  io.stderr:write("clients/nvim smoke test failed: " .. tostring(err) .. "\n")
  os.exit(1)
end
io.stdout:write("clients/nvim smoke test passed\n")
