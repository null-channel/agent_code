-- Editor context as content blocks (docs/clients.md section 2.3): text, a
-- selection, a file reference (from an `@` mention), a buffer's
-- diagnostics and the quickfix list as file references.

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

--- A file reference: the agent reads the file itself.
---@param path string relative to the workspace root, or absolute
---@param range {start_line: integer, end_line: integer}|nil
---@return table
function M.file(path, range)
  return { type = "file", path = path, range = range }
end

local SEVERITY = {
  [vim.diagnostic.severity.ERROR] = "error",
  [vim.diagnostic.severity.WARN] = "warning",
  [vim.diagnostic.severity.INFO] = "info",
  [vim.diagnostic.severity.HINT] = "hint",
}

--- A diagnostics block for a buffer, or nil when it has none.
---@param buf integer
---@param root string|nil the workspace root, for a relative path
---@return table|nil
function M.diagnostics(buf, root)
  local entries = {}
  local list = vim.diagnostic.get(buf)
  table.sort(list, function(a, b)
    if a.lnum ~= b.lnum then
      return a.lnum < b.lnum
    end
    return (a.severity or 9) < (b.severity or 9)
  end)
  for _, d in ipairs(list) do
    entries[#entries + 1] = {
      line = d.lnum + 1,
      severity = SEVERITY[d.severity] or "info",
      message = tostring(d.message or ""),
      source = d.source,
    }
  end
  if #entries == 0 then
    return nil
  end
  return { type = "diagnostics", path = M.buffer_path(buf, root), entries = entries }
end

--- The path of a file as the server should see it (see buffer_path).
---@param path string
---@param root string|nil
---@return string
function M.relative(path, root)
  local abs = vim.fs.normalize(vim.fn.fnamemodify(path, ":p"))
  if root and root ~= "" then
    root = vim.fs.normalize(root)
    local real = (vim.uv or vim.loop).fs_realpath(abs)
    for _, p in ipairs({ abs, real and vim.fs.normalize(real) or abs }) do
      if p:sub(1, #root + 1) == root .. "/" then
        return p:sub(#root + 2)
      end
    end
  end
  return abs
end

--- The quickfix list as file references, one per file with the lines its
--- entries name, plus one text block listing the entries' messages. Empty
--- when the list is.
---@param root string|nil
---@return table[]
function M.quickfix(root)
  local qf = vim.fn.getqflist({ items = 0, title = 0 })
  local blocks, by_path, order, lines = {}, {}, {}, {}
  for _, e in ipairs(qf.items or {}) do
    local name = e.bufnr and e.bufnr > 0 and vim.api.nvim_buf_get_name(e.bufnr) or ""
    if name ~= "" then
      local path = M.relative(name, root)
      local f = by_path[path]
      if not f then
        f = { first = nil, last = nil }
        by_path[path] = f
        order[#order + 1] = path
      end
      if e.lnum and e.lnum > 0 then
        local last = (e.end_lnum and e.end_lnum >= e.lnum) and e.end_lnum or e.lnum
        f.first = f.first and math.min(f.first, e.lnum) or e.lnum
        f.last = f.last and math.max(f.last, last) or last
      end
      local text = vim.trim(tostring(e.text or ""):gsub("\n", " "))
      lines[#lines + 1] = string.format("%s:%d: %s", path, e.lnum or 0, text)
    end
  end
  for _, path in ipairs(order) do
    local f = by_path[path]
    local range = f.first and { start_line = f.first, end_line = f.last } or nil
    blocks[#blocks + 1] = M.file(path, range)
  end
  if #lines > 0 then
    local title = qf.title and qf.title ~= "" and (" (" .. qf.title .. ")") or ""
    blocks[#blocks + 1] = M.text("Quickfix list" .. title .. ":\n" .. table.concat(lines, "\n"))
  end
  return blocks
end

--- A one-line description of a block for the prompt window.
---@param block table
---@return string
function M.describe(block)
  if block.type == "selection" or block.type == "file" then
    local r = block.range
    local text = block.path
    if r then
      text = text .. string.format(":%d-%d", r.start_line, r.end_line)
    end
    return (block.type == "file" and "@" or "") .. text
  elseif block.type == "diagnostics" then
    return string.format("%s (%d diagnostics)", block.path, #(block.entries or {}))
  elseif block.type == "text" then
    local first = (block.text or ""):match("^[^\n]*") or ""
    return '"' .. first:sub(1, 30) .. '"'
  end
  return block.type
end

return M
