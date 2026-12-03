-- The snacks.nvim backend for agentcode.pickers. Loaded only when snacks.nvim
-- with its picker is installed.

local M = {}

function M.select(items, opts, on_choice)
  local snacks = require("snacks")
  snacks.picker.select(items, {
    prompt = opts.prompt,
    format_item = function(item)
      return require("agentcode.pickers").label(opts, item)
    end,
    kind = opts.kind,
  }, on_choice)
end

return M
