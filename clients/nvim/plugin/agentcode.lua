-- Commands for agentcode.nvim. Subcommands are in lua/agentcode/commands.lua.
if vim.g.loaded_agentcode then
  return
end
vim.g.loaded_agentcode = true

vim.api.nvim_create_user_command("AgentCode", function(opts)
  require("agentcode.commands").run(opts)
end, {
  nargs = "*",
  range = true,
  desc = "agentcode: toggle the panel, or run a subcommand",
  complete = function(arglead, cmdline)
    return require("agentcode.commands").complete(arglead, cmdline)
  end,
})
