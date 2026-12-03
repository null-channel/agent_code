-- `:AgentCode trust`, `:AgentCode untrust` and `:AgentCode project`.
--
-- trust    shows what trusting the current project would load
--          (`project/config`) in a scratch window, then asks, with No as
--          the default. After a yes it reads the preview again and refuses
--          when anything differs from what was shown; only then does it
--          call `project/trust`.
-- untrust  asks, then withdraws trust.
-- project  shows the project's state and the same preview; asks nothing.
--
-- The window shows the server's text inertly (agentcode.trust.preview):
-- no modeline, no filetype (so no concealing), long lines wrapped.

local client = require("agentcode.client")
local preview = require("agentcode.trust.preview")
local trust = require("agentcode.trust")

local api = vim.api

local M = {}

M.buf = nil ---@type integer|nil
M.ns = api.nvim_create_namespace("agentcode.trust")

local function notify(msg, level)
  require("agentcode.text").notify(msg, level)
end

local function key()
  return require("agentcode.session").idempotency_key()
end

--- Shows the rendered preview in the project window, opening it if needed.
---@param shown agentcode.TrustPreview
---@param footer string[]|nil lines after the preview (this plugin's own words)
function M.show(shown, footer)
  if not (M.buf and api.nvim_buf_is_valid(M.buf)) then
    local buf = api.nvim_create_buf(false, true)
    pcall(api.nvim_buf_set_name, buf, "agentcode://project")
    local bo = vim.bo[buf]
    bo.buftype = "nofile"
    bo.bufhidden = "hide"
    bo.swapfile = false
    -- Text from the project's files: no modeline may take effect, and no
    -- filetype conceals any of it.
    bo.modeline = false
    vim.keymap.set("n", "q", "<cmd>close<cr>", { buffer = buf, silent = true })
    M.buf = buf
  end
  local lines = {}
  for i, l in ipairs(shown.lines) do
    lines[i] = require("agentcode.text").visible(l)
  end
  for _, l in ipairs(footer or {}) do
    lines[#lines + 1] = l
  end
  vim.bo[M.buf].modifiable = true
  api.nvim_buf_set_lines(M.buf, 0, -1, false, lines)
  vim.bo[M.buf].modifiable = false
  api.nvim_buf_clear_namespace(M.buf, M.ns, 0, -1)
  for _, n in ipairs(shown.problems) do
    pcall(api.nvim_buf_set_extmark, M.buf, M.ns, n - 1, 0, {
      line_hl_group = "DiagnosticWarn",
      priority = 200,
    })
  end
  local win = vim.fn.bufwinid(M.buf)
  if win == -1 then
    vim.cmd("botright split")
    win = api.nvim_get_current_win()
    api.nvim_win_set_buf(win, M.buf)
  end
  require("agentcode.ui.window").set_local(win, {
    wrap = true,
    conceallevel = 0,
    list = false,
  })
  pcall(api.nvim_win_set_cursor, win, { 1, 0 })
end

--- The window's text, for tests.
---@return string
function M.text()
  if not (M.buf and api.nvim_buf_is_valid(M.buf)) then
    return ""
  end
  return table.concat(api.nvim_buf_get_lines(M.buf, 0, -1, false), "\n")
end

--- `cb(project)` with the current directory's project; `opts.add` adds it
--- to the server when unknown. Says why when there is none.
local function with_project(opts, cb)
  local projects = require("agentcode.projects")
  local find = opts.add and projects.ensure or projects.lookup
  find(nil, function(err, project)
    if err then
      notify(
        "no project for " .. vim.fn.getcwd() .. ": " .. tostring(err.message),
        vim.log.levels.ERROR
      )
      return
    end
    if not project then
      notify(
        "no project on the server holds "
          .. vim.fn.getcwd()
          .. "; :AgentCode project or :AgentCode new adds it"
      )
      return
    end
    cb(trust.by_id[project.id] or project)
  end)
end

local function read_config(project, cb)
  client.call("project/config", { project_id = project.id }, function(err, cfg)
    if err or type(cfg) ~= "table" then
      notify(
        "could not read the project's configuration: " .. tostring(err and err.message),
        vim.log.levels.ERROR
      )
      return cb(nil)
    end
    project.trusted = cfg.trusted == true
    cb(cfg)
  end)
end

--- `:AgentCode project`: the state and the preview; asks nothing.
---@param cb fun(err: table|nil)|nil
function M.project(cb)
  cb = cb or function() end
  with_project({ add = true }, function(project)
    read_config(project, function(cfg)
      if not cfg then
        return cb({ message = "no preview" })
      end
      local footer = { "" }
      if cfg.trusted then
        footer[#footer + 1] = ":AgentCode untrust withdraws trust (asks first)."
      elseif #(cfg.files or {}) > 0 then
        footer[#footer + 1] = ":AgentCode trust trusts it, after showing this again and asking."
      end
      M.show(preview.render(project, cfg), footer)
      cb(nil)
    end)
  end)
end

local function set_trust(project, value, cb)
  -- As read just before asking: when it already has `value`, nothing
  -- changes and no event follows.
  if project.trusted == value then
    trust.expect[project.id] = nil
  else
    trust.expect[project.id] = value
  end
  client.call("project/trust", {
    project_id = project.id,
    trusted = value,
    idempotency_key = key(),
  }, function(err, result)
    if err or not (result and result.project) then
      trust.expect[project.id] = nil
      notify(
        trust.trust_error(err or { message = "no answer" }, project, value),
        vim.log.levels.ERROR
      )
      return cb(err or { message = "no answer" })
    end
    if result.project.trusted ~= value then
      trust.expect[project.id] = nil
    end
    trust.remember({ result.project })
    for _, view in pairs(require("agentcode.ui.session").views) do
      view:schedule()
    end
    cb(nil, result.project)
  end)
end

--- `:AgentCode trust`: preview, ask (No by default), read the preview again
--- and trust only when it is unchanged.
---@param cb fun(err: table|nil)|nil
function M.trust(cb)
  cb = cb or function() end
  with_project({ add = true }, function(project)
    read_config(project, function(shown)
      if not shown then
        return cb({ message = "no preview" })
      end
      if shown.trusted then
        M.show(preview.render(project, shown), {
          "",
          "This project is already trusted. :AgentCode untrust withdraws trust.",
        })
        notify("project " .. tostring(project.name) .. " is already trusted")
        return cb(nil)
      end
      M.show(preview.render(project, shown), {
        "",
        "Trust it? The question asks now; No is the default.",
      })
      local prompt = "agentcode: trust project "
        .. tostring(project.name)
        .. "? Its .agentcode/ files would be loaded and can run the commands shown"
      require("agentcode.pickers").select({ "No", "Yes, trust it" }, {
        prompt = prompt,
      }, function(choice)
        if choice ~= "Yes, trust it" then
          notify("project " .. tostring(project.name) .. " not trusted; nothing changed")
          return cb({ message = "cancelled" })
        end
        read_config(project, function(again)
          if not again then
            return cb({ message = "no preview" })
          end
          if not preview.same(shown, again) then
            M.show(preview.render(project, again), {
              "",
              "This is the configuration as it is now. It changed after it was shown, so nothing was trusted.",
            })
            notify(
              "the project's configuration changed after it was shown, so nothing was trusted; the window shows it as it is now, and :AgentCode trust asks again",
              vim.log.levels.ERROR
            )
            return cb({ message = "changed" })
          end
          set_trust(project, true, function(err, p)
            if err then
              return cb(err)
            end
            M.show(preview.render(p, again), {
              "",
              "Trusted. :AgentCode untrust withdraws trust.",
            })
            notify(
              "project "
                .. tostring(p.name)
                .. " is trusted: its .agentcode/ files are loaded, and its agents are offered in this project"
            )
            cb(nil)
          end)
        end)
      end)
    end)
  end)
end

--- `:AgentCode untrust`: asks, then withdraws trust.
---@param cb fun(err: table|nil)|nil
function M.untrust(cb)
  cb = cb or function() end
  with_project({ add = false }, function(project)
    read_config(project, function(cfg)
      if not cfg then
        return cb({ message = "no state" })
      end
      if not cfg.trusted then
        notify("project " .. tostring(project.name) .. " is not trusted; nothing to change")
        return cb(nil)
      end
      require("agentcode.pickers").select({ "No", "Yes, stop trusting it" }, {
        prompt = "agentcode: stop trusting project "
          .. tostring(project.name)
          .. "? Its .agentcode/ files would be ignored, and sessions on its own agents could not start another turn",
      }, function(choice)
        if choice ~= "Yes, stop trusting it" then
          notify("project " .. tostring(project.name) .. " is still trusted; nothing changed")
          return cb({ message = "cancelled" })
        end
        set_trust(project, false, function(err, p)
          if err then
            return cb(err)
          end
          notify(
            "project "
              .. tostring(p.name)
              .. " is no longer trusted: its .agentcode/ files are ignored, and sessions on its own agents cannot start another turn"
          )
          if M.buf and vim.fn.bufwinid(M.buf) ~= -1 then
            M.show(preview.render(p, vim.tbl_extend("force", cfg, { trusted = false })))
          end
          cb(nil)
        end)
      end)
    end)
  end)
end

return M
