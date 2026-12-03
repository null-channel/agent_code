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
  opts = vim.tbl_extend("force", {}, opts or {})
  -- Item text holds server data (titles, labels); pickers show one line
  -- per item and some write them into a buffer, where a newline fails.
  local format_item = opts.format_item
  opts.format_item = function(item)
    local text = format_item and format_item(item) or item
    return M.one_line(text)
  end
  if opts.prompt then
    opts.prompt = M.one_line(opts.prompt)
  end
  local name = M.backend()
  if name then
    local ok, backend = pcall(require, M.backends[name].module)
    if ok then
      local done, err = pcall(backend.select, items, opts, on_choice)
      if done then
        return
      end
      require("agentcode.text").notify(
        "the " .. name .. " picker failed (" .. tostring(err) .. "); using vim.ui.select",
        vim.log.levels.DEBUG
      )
    end
  end
  if M.is_builtin_select() then
    M.fit_rows(opts, #items)
  end
  vim.ui.select(items, opts, on_choice)
end

--- True when vim.ui.select is Neovim's own, which prints the prompt and
--- "N: item" lines with inputlist(), where the screen wraps long lines.
---@return boolean
function M.is_builtin_select()
  local ok, info = pcall(debug.getinfo, vim.ui.select, "S")
  return ok
    and type(info) == "table"
    and type(info.source) == "string"
    and info.source:find("vim/ui.lua", 1, true) ~= nil
end

--- Cuts the prompt and each item to one screen row for inputlist(): a
--- wrapped line would let padded server text start a row of its own, such
--- as a fake "1: Deny" above the real choices. The cut is said in words
--- ("… (N more characters)"); a permission's whole text is in the preview.
---@param opts table select options, prompt and format_item already one-line
---@param count integer number of items
function M.fit_rows(opts, count)
  local fit = require("agentcode.text").fit
  local cols = math.max(vim.o.columns - 1, 1)
  if opts.prompt then
    opts.prompt = fit(opts.prompt, cols)
  end
  local format_item = opts.format_item
  -- The built-in list writes "%d: " before each item.
  local room = cols - #tostring(count) - 2
  opts.format_item = function(item)
    return fit(format_item(item), room)
  end
end

--- Text on one line: newlines show as ⏎ and other control characters as
--- symbols (agentcode.text.one_line), so text from the server cannot fake
--- a line of its own, such as another numbered choice.
---@param text any
---@param max integer|nil
---@return string
function M.one_line(text, max)
  return require("agentcode.text").one_line(text, max)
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
  M.select({ "Yes", "No" }, { prompt = prompt }, function(choice)
    cb(choice == "Yes")
  end)
end

return M
