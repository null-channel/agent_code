-- `:AgentCode trust`, `:AgentCode untrust` and `:AgentCode project`.
--
-- trust    shows what trusting the current project would load
--          (`project/config`) in a scratch window, then asks, with No as
--          the default (counting the allow rules, the project's and its
--          agents', and the agents that default to full access or auto). After
--          a yes it calls `project/trust` with the preview's digest, so
--          the server trusts exactly what was shown or refuses (conflict)
--          when the files changed since; then the new preview is shown and
--          nothing is trusted. From a server that sends no digest it reads
--          the preview again and refuses here when anything differs.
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

--- Draws the screen now, when a UI shows it: a question that follows
--- can block the screen before it would be drawn.
local function draw()
  if #api.nvim_list_uis() > 0 then
    pcall(vim.cmd.redraw)
  end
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
  -- The preview's values were made visible as it was rendered; the guard
  -- only catches a control character that was not.
  local lines = {}
  for i, l in ipairs(shown.lines) do
    lines[i] = require("agentcode.text").guard(l)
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
  -- Line numbers, and a mark at the start of every wrapped row: a long or
  -- padded value that wraps cannot start a row that reads like a line of
  -- the listing (a fake "runs:"), because only real lines are numbered.
  require("agentcode.ui.window").set_local(win, {
    wrap = true,
    conceallevel = 0,
    list = false,
    number = true,
    relativenumber = false,
    breakindent = false,
    showbreak = "↪ ",
  })
  -- As tall as the text needs, leaving room for the question below it.
  local room = math.max(5, vim.o.lines - vim.o.cmdheight - 10)
  local ok, h = pcall(api.nvim_win_text_height, win, {})
  local need = ok and type(h) == "table" and h.all or #lines
  pcall(api.nvim_win_set_height, win, math.max(3, math.min(need, room)))
  pcall(api.nvim_win_set_cursor, win, { 1, 0 })
  M.watch(win)
end

--- True when the window shows the whole preview at once.
---@param win integer
---@return boolean
local function fits(win)
  local ok, h = pcall(api.nvim_win_text_height, win, {})
  if not ok or type(h) ~= "table" then
    return false
  end
  return h.all <= api.nvim_win_get_height(win)
end

--- True when the window shows the preview's last line.
---@param win integer
---@return boolean
local function at_end(win)
  if not (M.buf and api.nvim_win_is_valid(win)) then
    return false
  end
  return vim.fn.line("w$", win) >= api.nvim_buf_line_count(M.buf)
end

-- What the person has been able to read: the configuration last shown, and
-- whether the window has been scrolled to its end since.
M.seen = { cfg = nil, to_end = false }

--- Records it when the person scrolls the window to the end.
---@param win integer
function M.watch(win)
  M.augroup = M.augroup or api.nvim_create_augroup("agentcode.trust.preview", { clear = true })
  api.nvim_clear_autocmds({ group = M.augroup, buffer = M.buf })
  api.nvim_create_autocmd({ "CursorMoved", "WinScrolled" }, {
    group = M.augroup,
    buffer = M.buf,
    callback = function()
      local w = vim.fn.bufwinid(M.buf)
      if w ~= -1 and at_end(w) then
        M.seen.to_end = true
      end
    end,
  })
  if fits(win) then
    M.seen.to_end = true
  end
end

--- The window's text, for tests.
---@return string
function M.text()
  if not (M.buf and api.nvim_buf_is_valid(M.buf)) then
    return ""
  end
  return table.concat(api.nvim_buf_get_lines(M.buf, 0, -1, false), "\n")
end

--- Shows the preview of `cfg`. What the person has read of it (scrolled
--- to the end) is kept while the configuration stays the same.
---@param project table
---@param cfg table a ProjectConfigResult
---@param footer string[]|nil
function M.display(project, cfg, footer)
  if not (M.seen.cfg and preview.same(M.seen.cfg, cfg)) then
    M.seen = { cfg = cfg, to_end = false }
  elseif M.buf and api.nvim_buf_is_valid(M.buf) then
    local win = vim.fn.bufwinid(M.buf)
    if win ~= -1 and at_end(win) then
      M.seen.to_end = true
    end
  end
  M.show(preview.render(project, cfg), footer)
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
      M.display(project, cfg, footer)
      cb(nil)
    end)
  end)
end

--- Calls `project/trust`. With `digest` (of the preview shown), the server
--- trusts only while the files still match it; a `conflict` then means
--- they changed since, and is passed to `cb` unannounced for the caller to
--- say so.
local function set_trust(project, value, cb, digest)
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
    digest = digest,
    idempotency_key = key(),
  }, function(err, result)
    if err or not (result and result.project) then
      trust.expect[project.id] = nil
      if digest and err and err.code == trust.CONFLICT then
        return cb(err)
      end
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

--- The question `:AgentCode trust` asks about `cfg`: one line, counting
--- the allow rules (the project's own and its agents'), the agents that
--- default to full access or auto, and anything that cannot be listed,
--- when there are any. The counts come before the project's name: a
--- prompt cut to the screen's width (agentcode.pickers.fit_rows) cuts the
--- server's text, not the counts. The preview ends with the same counts
--- in full, right above the question.
---@param project table
---@param cfg table a ProjectConfigResult
---@return string
function M.question(project, cfg)
  local q = "agentcode: " .. require("agentcode.trust.rules").question_counts(cfg)
  return q
    .. "Trust project "
    .. tostring(project.name)
    .. "? Its .agentcode/ files would be loaded and can run the commands shown"
end

--- Says that the configuration changed since it was shown and shows it as
--- it is now (`again`, or read now); nothing was trusted.
local function changed(project, cb, again)
  local function show(cfg)
    if cfg then
      M.display(project, cfg, {
        "",
        "This is the configuration as it is now. It changed since it was shown, so nothing was trusted.",
      })
    end
    notify(
      "the project's configuration changed since it was shown, so nothing was trusted; the window shows it as it is now, and :AgentCode trust asks again",
      vim.log.levels.ERROR
    )
    cb({ message = "changed" })
  end
  if again then
    return show(again)
  end
  read_config(project, show)
end

--- After `project/trust`: says it is trusted and shows what was trusted.
local function trusted(err, p, cfg, cb)
  if err then
    return cb(err)
  end
  M.display(p, cfg, {
    "",
    "Trusted. :AgentCode untrust withdraws trust.",
  })
  notify(
    "project "
      .. tostring(p.name)
      .. " is trusted: its .agentcode/ files are loaded, and its agents are offered in this project"
  )
  cb(nil)
end

--- `:AgentCode trust`: preview, ask (No by default), then trust exactly
--- what was shown: with the preview's digest the server refuses when the
--- files changed since; from a server without digests the preview is read
--- again and compared here.
---@param cb fun(err: table|nil)|nil
function M.trust(cb)
  cb = cb or function() end
  with_project({ add = true }, function(project)
    read_config(project, function(shown)
      if not shown then
        return cb({ message = "no preview" })
      end
      if shown.trusted then
        M.display(project, shown, {
          "",
          "This project is already trusted. :AgentCode untrust withdraws trust.",
        })
        notify("project " .. tostring(project.name) .. " is already trusted")
        return cb(nil)
      end
      M.display(project, shown, {
        "",
        "Trust it? The question asks now; No is the default.",
      })
      if not M.seen.to_end then
        -- The question would cover the window before the person could
        -- read past its first screen: let them read it all first.
        M.display(project, shown, {
          "",
          "This is longer than the window. Read it to the end (G goes there), then",
          ":AgentCode trust again asks whether to trust it.",
        })
        local win = vim.fn.bufwinid(M.buf)
        if win ~= -1 then
          api.nvim_set_current_win(win)
        end
        draw()
        notify("read it to the end first, then :AgentCode trust asks")
        return cb({ message = "read first" })
      end
      -- Draw the preview before the question, which may block the screen.
      draw()
      require("agentcode.pickers").select({ "No", "Yes, trust it" }, {
        prompt = M.question(project, shown),
      }, function(choice)
        if choice ~= "Yes, trust it" then
          notify("project " .. tostring(project.name) .. " not trusted; nothing changed")
          return cb({ message = "cancelled" })
        end
        local digest = preview.digest(shown)
        if digest then
          -- The server trusts exactly what was shown, or refuses.
          return set_trust(project, true, function(err, p)
            if err and err.code == trust.CONFLICT then
              return changed(project, cb)
            end
            trusted(err, p, shown, cb)
          end, digest)
        end
        -- A server without digests: read it again and compare here.
        read_config(project, function(again)
          if not again then
            return cb({ message = "no preview" })
          end
          if not preview.same(shown, again) then
            return changed(project, cb, again)
          end
          set_trust(project, true, function(err, p)
            trusted(err, p, again, cb)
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
            M.display(p, vim.tbl_extend("force", cfg, { trusted = false }))
          end
          cb(nil)
        end)
      end)
    end)
  end)
end

return M
