-- The Telescope backend for agentcode.pickers. Loaded only when Telescope is
-- installed.

local M = {}

function M.select(items, opts, on_choice)
  local pickers = require("telescope.pickers")
  local finders = require("telescope.finders")
  local conf = require("telescope.config").values
  local actions = require("telescope.actions")
  local action_state = require("telescope.actions.state")
  local label = require("agentcode.pickers").label
  local indexed = {}
  for i, item in ipairs(items) do
    indexed[i] = { item = item, index = i }
  end
  pickers
    .new({}, {
      prompt_title = opts.prompt or "agentcode",
      finder = finders.new_table({
        results = indexed,
        entry_maker = function(e)
          local text = label(opts, e.item)
          return { value = e, display = text, ordinal = text }
        end,
      }),
      sorter = conf.generic_sorter({}),
      attach_mappings = function(bufnr)
        actions.select_default:replace(function()
          local selected = action_state.get_selected_entry()
          actions.close(bufnr)
          if selected then
            on_choice(selected.value.item, selected.value.index)
          else
            on_choice(nil, nil)
          end
        end)
        return true
      end,
    })
    :find()
end

return M
