-- Buffers of files the agent changed: an unmodified buffer is reloaded from
-- disk; a buffer with unsaved changes is left alone, marked
-- (b:agentcode_changed_on_disk) and the user is offered
-- `:AgentCode diff --disk`, which compares the buffer with the file. The
-- mark goes when the buffer is written or reloaded.

local M = {}

local api = vim.api

M.ns = api.nvim_create_namespace("agentcode.reload")

local group = api.nvim_create_augroup("agentcode.reload", { clear = true })

local function notify(msg, level)
  vim.notify("agentcode: " .. msg, level or vim.log.levels.INFO)
end

local function norm(path)
  local real = (vim.uv or vim.loop).fs_realpath(path) or path
  return vim.fs.normalize(real)
end

--- The loaded buffer holding `path`, if any.
---@param path string absolute
---@return integer|nil
function M.find_buffer(path)
  local want = norm(path)
  for _, buf in ipairs(api.nvim_list_bufs()) do
    if api.nvim_buf_is_loaded(buf) and vim.bo[buf].buftype == "" then
      local name = api.nvim_buf_get_name(buf)
      if name ~= "" and (name == path or norm(name) == want) then
        return buf
      end
    end
  end
  return nil
end

--- Clears a buffer's changed-on-disk mark.
---@param buf integer
function M.unmark(buf)
  if api.nvim_buf_is_valid(buf) then
    vim.b[buf].agentcode_changed_on_disk = nil
    api.nvim_buf_clear_namespace(buf, M.ns, 0, -1)
  end
end

--- Marks a buffer whose file changed on disk under unsaved changes.
---@param buf integer
---@param why string
function M.mark(buf, why)
  vim.b[buf].agentcode_changed_on_disk = why
  api.nvim_buf_clear_namespace(buf, M.ns, 0, -1)
  pcall(api.nvim_buf_set_extmark, buf, M.ns, 0, 0, {
    virt_lines = {
      { { "agentcode: " .. why .. " — :AgentCode diff --disk compares", "WarningMsg" } },
    },
    virt_lines_above = true,
  })
  api.nvim_create_autocmd({ "BufWritePost", "BufReadPost" }, {
    group = group,
    buffer = buf,
    once = true,
    callback = function()
      M.unmark(buf)
    end,
  })
end

--- Reloads one buffer from disk without asking. The buffer must have no
--- unsaved changes.
---@param buf integer
function M.reload_buffer(buf)
  local saved = vim.bo[buf].autoread
  vim.bo[buf].autoread = true
  pcall(vim.cmd, "checktime " .. buf)
  vim.bo[buf].autoread = saved
end

--- Brings the buffers of changed files up to date: reloads the unmodified
--- ones, marks the rest. Returns the buffers left unreloaded.
---@param paths string[] absolute paths
---@param why string|nil what changed them, for the mark ("the agent changed it")
---@return integer[]
function M.files_changed(paths, why)
  why = why or "the agent changed this file on disk"
  local conflicts = {}
  for _, path in ipairs(paths) do
    local buf = M.find_buffer(path)
    if buf then
      if vim.bo[buf].modified then
        M.mark(buf, why)
        conflicts[#conflicts + 1] = buf
      else
        M.reload_buffer(buf)
      end
    end
  end
  if #conflicts > 0 then
    local names = {}
    for _, buf in ipairs(conflicts) do
      names[#names + 1] = vim.fn.fnamemodify(api.nvim_buf_get_name(buf), ":~:.")
    end
    notify(
      table.concat(names, ", ")
        .. (#conflicts == 1 and " has" or " have")
        .. " unsaved changes and changed on disk; not reloaded. "
        .. ":AgentCode diff --disk compares the buffer with the file.",
      vim.log.levels.WARN
    )
  end
  return conflicts
end

return M
