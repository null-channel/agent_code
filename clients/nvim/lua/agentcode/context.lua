-- Editor context as content blocks. This package builds text and selection
-- blocks; file mentions, diagnostics and the quickfix list (docs/clients.md
-- section 2.3) are the next package's and slot in here as more builders.

local M = {}

--- A text block.
---@param text string
---@return table
function M.text(text)
  return { type = "text", text = text }
end

--- The path of a buffer as the server should see it: relative to `root`
--- when the file is inside it, absolute otherwise.
---@param buf integer
---@param root string|nil
---@return string
function M.buffer_path(buf, root)
  local name = vim.api.nvim_buf_get_name(buf)
  if name == "" then
    return "[No Name]"
  end
  local abs = vim.fs.normalize(vim.fn.fnamemodify(name, ":p"))
  if root and root ~= "" then
    root = vim.fs.normalize(root)
    -- Project roots are stored resolved; try the resolved file path too.
    local real = (vim.uv or vim.loop).fs_realpath(abs)
    for _, p in ipairs({ abs, real and vim.fs.normalize(real) or abs }) do
      if p:sub(1, #root + 1) == root .. "/" then
        return p:sub(#root + 2)
      end
    end
  end
  return abs
end

--- A selection block for lines `first`..`last` (1-based, inclusive) of a
--- buffer.
---@param buf integer
---@param first integer
---@param last integer
---@param root string|nil the workspace root, for a relative path
---@return table
function M.selection(buf, first, last, root)
  if first > last then
    first, last = last, first
  end
  local lines = vim.api.nvim_buf_get_lines(buf, first - 1, last, false)
  return {
    type = "selection",
    path = M.buffer_path(buf, root),
    range = { start_line = first, end_line = last },
    text = table.concat(lines, "\n"),
  }
end

--- A one-line description of a block for the prompt window.
---@param block table
---@return string
function M.describe(block)
  if block.type == "selection" or block.type == "file" then
    local r = block.range
    return block.path .. (r and string.format(":%d-%d", r.start_line, r.end_line) or "")
  end
  return block.type
end

return M
