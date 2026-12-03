-- Pickers: one `select(items, opts, on_choice)` with vim.ui.select's
-- signature. It uses Telescope, fzf-lua or snacks.nvim when one is
-- installed (detected when a picker opens, never required) and
-- vim.ui.select otherwise. `config.picker` chooses: "auto" (the default),
-- "builtin", "telescope", "fzf-lua" or "snacks".
--
-- A backend shows the list and calls `on_choice(item, index)` with the pick.
-- Cancelling calls `on_choice(nil)` where the backend reports it.

local config = require("agentcode.config")

local M = {}

-- Backend name to the module that implements it and the check for the
-- plugin it needs.
M.backends = {
  telescope = {
    module = "agentcode.pickers.telescope",
    available = function()
      return pcall(require, "telescope.pickers")
    end,
  },
  ["fzf-lua"] = {
    module = "agentcode.pickers.fzf",
    available = function()
      return pcall(require, "fzf-lua")
    end,
  },
  snacks = {
    module = "agentcode.pickers.snacks",
    available = function()
      local ok, snacks = pcall(require, "snacks")
      return ok and type(snacks) == "table" and snacks.picker ~= nil
    end,
  },
}

M.order = { "telescope", "fzf-lua", "snacks" }

--- The backend to use now, or nil for vim.ui.select.
---@return string|nil
function M.backend()
  local want = config.get().picker or "auto"
  if want == "builtin" or want == false then
    return nil
  end
  if want ~= "auto" then
    local b = M.backends[want]
    if b and b.available() then
      return want
    end
    return nil
  end
  for _, name in ipairs(M.order) do
    if M.backends[name].available() then
      return name
    end
  end
  return nil
end

--- Shows `items` and calls `on_choice(item, index)` with the one picked.
---@param items any[]
---@param opts {prompt: string|nil, format_item: (fun(item: any): string)|nil, kind: string|nil}
---@param on_choice fun(item: any|nil, index: integer|nil)
function M.select(items, opts, on_choice)
  opts = opts or {}
  local name = M.backend()
  if name then
    local ok, backend = pcall(require, M.backends[name].module)
    if ok then
      local done, err = pcall(backend.select, items, opts, on_choice)
      if done then
        return
      end
      vim.notify(
        "agentcode: the " .. name .. " picker failed (" .. tostring(err) .. "); using vim.ui.select",
        vim.log.levels.DEBUG
      )
    end
  end
  vim.ui.select(items, opts, on_choice)
end

--- The text an item shows.
---@param opts table
---@param item any
---@return string
function M.label(opts, item)
  if opts.format_item then
    return tostring(opts.format_item(item))
  end
  return tostring(item)
end

--- Asks yes or no with the picker; `cb(true)` only for yes.
---@param prompt string
---@param cb fun(yes: boolean)
function M.confirm(prompt, cb)
  vim.ui.select({ "Yes", "No" }, { prompt = prompt }, function(choice)
    cb(choice == "Yes")
  end)
end

return M
