-- The panel: the session buffer with the prompt buffer under it, placed at
-- the side or edge the configuration names.

local config = require("agentcode.config")
local prompt = require("agentcode.ui.prompt")
local session_ui = require("agentcode.ui.session")

local api = vim.api

local M = {}

M.session_win = nil ---@type integer|nil
M.prompt_win = nil ---@type integer|nil
M.placeholder = nil ---@type integer|nil

local function valid(win)
  return win ~= nil and api.nvim_win_is_valid(win)
end

---@return boolean
function M.is_open()
  return valid(M.session_win) or valid(M.prompt_win)
end

--- Writes the placeholder's text: the header, with the trust marker of the
--- working directory's project when it has one.
function M.refresh_placeholder()
  local buf = M.placeholder
  if not (buf and api.nvim_buf_is_valid(buf)) then
    return
  end
  local lines = { "# agentcode" }
  local marker = require("agentcode.trust").marker(nil)
  if marker then
    lines[#lines + 1] = marker
  end
  vim.list_extend(lines, {
    "",
    "No session yet.",
    "",
    "  :AgentCode new [agent]   start one in this project",
    "  :AgentCode sessions      pick one",
  })
  vim.bo[buf].modifiable = true
  api.nvim_buf_set_lines(buf, 0, -1, false, lines)
  vim.bo[buf].modifiable = false
end

local function placeholder_buf()
  if M.placeholder and api.nvim_buf_is_valid(M.placeholder) then
    M.refresh_placeholder()
    return M.placeholder
  end
  local buf = api.nvim_create_buf(false, true)
  vim.bo[buf].bufhidden = "hide"
  vim.bo[buf].filetype = "markdown"
  M.placeholder = buf
  M.refresh_placeholder()
  return buf
end

local function session_buf(session)
  if session then
    return session_ui.get(session).buf
  end
  return placeholder_buf()
end

local function size(ratio, total)
  if ratio <= 1 then
    return math.max(20, math.floor(total * ratio))
  end
  return math.floor(ratio)
end

--- The prompt window's options, local to the prompt buffer in it.
---@param win integer
function M.setup_prompt_window(win)
  vim.wo[win].winfixheight = true
  require("agentcode.ui.window").set_local(win, {
    number = false,
    relativenumber = false,
    signcolumn = "no",
    winbar = "%{%v:lua.require'agentcode.ui.prompt'.winbar()%}",
  })
end

local function open_windows(buf)
  local p = config.get().panel
  local pos = p.position or "right"
  if pos == "left" then
    vim.cmd("topleft vsplit")
    api.nvim_win_set_width(0, size(p.width, vim.o.columns))
  elseif pos == "bottom" then
    vim.cmd("botright split")
    api.nvim_win_set_height(0, size(p.height, vim.o.lines))
  elseif pos == "top" then
    vim.cmd("topleft split")
    api.nvim_win_set_height(0, size(p.height, vim.o.lines))
  else
    vim.cmd("botright vsplit")
    api.nvim_win_set_width(0, size(p.width, vim.o.columns))
  end
  M.session_win = api.nvim_get_current_win()
  api.nvim_win_set_buf(M.session_win, buf)
  vim.cmd("belowright split")
  M.prompt_win = api.nvim_get_current_win()
  api.nvim_win_set_buf(M.prompt_win, prompt.get_buf())
  api.nvim_win_set_height(M.prompt_win, p.prompt_height or 8)
  M.setup_prompt_window(M.prompt_win)
end

local function to_end(win)
  if valid(win) then
    local buf = api.nvim_win_get_buf(win)
    pcall(api.nvim_win_set_cursor, win, { api.nvim_buf_line_count(buf), 0 })
  end
end

--- Opens the panel (or shows another session in it) and focuses the prompt.
---@param session agentcode.Session|nil the current session when nil
function M.open(session)
  session = session or require("agentcode.sessions").current()
  local buf = session_buf(session)
  if valid(M.session_win) then
    api.nvim_win_set_buf(M.session_win, buf)
  else
    if valid(M.prompt_win) then
      api.nvim_win_close(M.prompt_win, true)
    end
    open_windows(buf)
  end
  if not valid(M.prompt_win) then
    api.nvim_set_current_win(M.session_win)
    vim.cmd("belowright split")
    M.prompt_win = api.nvim_get_current_win()
    api.nvim_win_set_buf(M.prompt_win, prompt.get_buf())
    api.nvim_win_set_height(M.prompt_win, config.get().panel.prompt_height or 8)
    M.setup_prompt_window(M.prompt_win)
  end
  if session then
    session_ui.setup_window(M.session_win)
    session_ui.get(session):flush()
  end
  to_end(M.session_win)
  api.nvim_set_current_win(M.prompt_win)
  -- A project with its own configuration that is not trusted: said once.
  require("agentcode.trust").on_panel_open()
end

--- Hides the panel; the buffers stay.
function M.close()
  for _, win in ipairs({ M.prompt_win, M.session_win }) do
    if valid(win) then
      if #api.nvim_list_wins() > 1 then
        api.nvim_win_close(win, true)
      else
        -- The last window cannot close; show an empty buffer instead.
        api.nvim_win_set_buf(win, api.nvim_create_buf(true, false))
      end
    end
  end
  M.session_win, M.prompt_win = nil, nil
end

function M.toggle()
  if M.is_open() then
    M.close()
  else
    M.open()
  end
end

--- Shows a session in the panel if the panel is open.
---@param session agentcode.Session
function M.show(session)
  if valid(M.session_win) then
    api.nvim_win_set_buf(M.session_win, session_buf(session))
    session_ui.setup_window(M.session_win)
    to_end(M.session_win)
  end
end

return M
