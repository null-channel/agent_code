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
  require("agentcode.text").notify(msg, level)
end

local function norm(path)
  local real = (vim.uv or vim.loop).fs_realpath(path) or path
  -- No `$VAR` expansion: a name is a name.
  return vim.fs.normalize(real, { expand_env = false })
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
  -- The buffer number as an argument, never a command line built from text.
  pcall(vim.cmd.checktime, buf)
  vim.bo[buf].autoread = saved
end

local DELETED = "this file was deleted on disk; the buffer keeps its text"

local function names_of(bufs)
  local names = {}
  for _, buf in ipairs(bufs) do
    names[#names + 1] = vim.fn.fnamemodify(api.nvim_buf_get_name(buf), ":~:.")
  end
  return table.concat(names, ", ")
end

--- Brings the buffers of changed files up to date: reloads the unmodified
--- ones, marks the rest. A buffer whose file no longer exists (deleted by
--- the agent or by a revert) is never reloaded: it keeps its text and is
--- marked, saved changes or not, so it does not sit there silently stale.
--- Returns the buffers left unreloaded.
---@param paths string[] absolute paths
---@param why string|nil what changed them, for the mark ("the agent changed it")
---@return integer[]
function M.files_changed(paths, why)
  why = why or "the agent changed this file on disk"
  local conflicts, deleted = {}, {}
  for _, path in ipairs(paths) do
    local buf = M.find_buffer(path)
    if buf then
      if not (vim.uv or vim.loop).fs_stat(path) then
        if vim.b[buf].agentcode_changed_on_disk ~= DELETED then
          M.mark(buf, DELETED)
          deleted[#deleted + 1] = buf
        end
      elseif vim.bo[buf].modified then
        M.mark(buf, why)
        conflicts[#conflicts + 1] = buf
      else
        M.reload_buffer(buf)
      end
    end
  end
  if #conflicts > 0 then
    notify(
      names_of(conflicts)
        .. (#conflicts == 1 and " has" or " have")
        .. " unsaved changes and changed on disk; not reloaded. "
        .. ":AgentCode diff --disk compares the buffer with the file.",
      vim.log.levels.WARN
    )
  end
  if #deleted > 0 then
    notify(
      names_of(deleted)
        .. (#deleted == 1 and " was" or " were")
        .. " deleted on disk; the buffer keeps its text"
        .. " (:write puts the file back, :bdelete! drops it).",
      vim.log.levels.WARN
    )
  end
  vim.list_extend(conflicts, deleted)
  return conflicts
end

return M
