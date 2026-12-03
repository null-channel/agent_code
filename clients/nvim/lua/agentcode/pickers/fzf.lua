-- The fzf-lua backend for agentcode.pickers. Loaded only when fzf-lua is
-- installed.

local M = {}

function M.select(items, opts, on_choice)
  local fzf = require("fzf-lua")
  local label = require("agentcode.pickers").label
  local lines = {}
  for i, item in ipairs(items) do
    -- The index leads each line, so the pick maps back to its item.
    lines[i] = string.format("%d\t%s", i, (label(opts, item):gsub("[\n\t]", " ")))
  end
  fzf.fzf_exec(lines, {
    prompt = (opts.prompt or "agentcode") .. "> ",
    fzf_opts = { ["--delimiter"] = "\t", ["--with-nth"] = "2..", ["--no-multi"] = true },
    actions = {
      ["default"] = function(selected)
        local index = selected and selected[1] and tonumber(selected[1]:match("^(%d+)"))
        if index then
          on_choice(items[index], index)
        else
          on_choice(nil, nil)
        end
      end,
    },
  })
end

return M
