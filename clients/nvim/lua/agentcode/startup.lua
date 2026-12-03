-- When Neovim starts: offer to reopen the most recent session of the
-- current directory's project. It asks only when a server is already
-- running (a `--no-start` bridge asks it), so opening Neovim never starts a
-- server, and it asks nothing when the project has no session.

local config = require("agentcode.config")
local projects = require("agentcode.projects")

local M = {}

M.offered = false
-- "idle", "checking", then "nothing" (no server, no session, or turned
-- off), "asked", "reopened" or "declined".
M.state = "idle"

--- `cb(summary|nil)` with the project's most recent unarchived session.
---@param dir string
---@param cb fun(summary: table|nil)
function M.most_recent(dir, cb)
  local root = projects.normalize(dir)
  local probe = require("agentcode.probe")
  probe.run({
    { "project/list", vim.empty_dict() },
    function(results)
      local project = projects.find(results[1] and results[1].projects, root)
      if not project then
        return nil
      end
      return { "session/list", { project_id = project.id, limit = 1 } }
    end,
  }, function(err, results)
    if err then
      return cb(nil)
    end
    local list = results[2]
    cb(list and list.items and list.items[1] or nil)
  end)
end

--- Asks about reopening. Called once, after VimEnter.
function M.offer()
  if M.offered then
    return
  end
  M.offered = true
  if config.get().startup.reopen ~= "ask" or require("agentcode.sessions").current() then
    M.state = "nothing"
    return
  end
  M.state = "checking"
  M.most_recent(vim.fn.getcwd(), function(summary)
    if not summary or require("agentcode.sessions").current() then
      M.state = "nothing"
      return
    end
    M.state = "asked"
    local text = string.format(
      "agentcode: reopen %s (%s, %s)?",
      summary.title or summary.id,
      summary.agent_id or "?",
      summary.status or "?"
    )
    require("agentcode.pickers").confirm(text, function(yes)
      if yes then
        M.state = "reopened"
        require("agentcode").open_session(summary.id)
      else
        M.state = "declined"
      end
    end)
  end)
end

--- Schedules the offer for when Neovim has started.
function M.schedule()
  if M.offered then
    return
  end
  if vim.v.vim_did_enter == 1 then
    vim.schedule(M.offer)
  else
    vim.api.nvim_create_autocmd("VimEnter", {
      once = true,
      callback = function()
        vim.schedule(M.offer)
      end,
    })
  end
end

return M
