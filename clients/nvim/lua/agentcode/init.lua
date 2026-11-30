-- agentcode.nvim: Neovim client for the agentcode server.
-- Placeholder created by work package F1. Owners: C14 (rpc, state, session and
-- prompt buffers), then A4 (requests, review, pickers, usage, statusline,
-- health). Governed by docs/clients.md section 2.

local M = {}

---@class agentcode.Config
M.config = {}

--- Configure the plugin. Does nothing yet.
---@param opts? agentcode.Config
function M.setup(opts)
  M.config = vim.tbl_deep_extend("force", M.config, opts or {})
end

return M
