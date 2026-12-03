-- Window options for the plugin's windows, set local to the buffer the
-- window shows (as `:setlocal` does). Another buffer shown in that window
-- later gets its own values back, so nothing leaks into the user's buffers.

local M = {}

--- Sets window options local to the buffer `win` shows.
---@param win integer
---@param options table<string, any>
function M.set_local(win, options)
  for name, value in pairs(options) do
    pcall(vim.api.nvim_set_option_value, name, value, { scope = "local", win = win })
  end
end

return M
