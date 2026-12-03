-- Completion in the prompt buffer, with Neovim's own popup menu (no plugin
-- needed):
--
--   @<text>   project files through `fs/search` (scoped to the session's
--             workspace). A completed path becomes a `file` reference block,
--             sent while `@path` is still in the prompt; the file's text is
--             not pasted.
--   /<text>   at the start of the prompt: the slash commands the session's
--             agent advertises (`capabilities.commands`).
--
-- `M.items(kind, prefix, cb)` gives the same items to a completion plugin's
-- source.

local client = require("agentcode.client")
local config = require("agentcode.config")
local text = require("agentcode.text")

local api = vim.api
local uv = vim.uv or vim.loop

local M = {}

local FILE_TAG = "agentcode-file:"

local function session()
  return require("agentcode.sessions").current()
end

--- What is being completed at the cursor: `kind`, the 1-based byte column
--- where the completed word starts, and the text typed after its marker.
---@param line string
---@param col integer bytes before the cursor
---@param row integer 1-based line
---@return string|nil kind, integer|nil start, string|nil prefix
function M.context(line, col, row)
  local before = line:sub(1, col)
  local start, prefix = before:match("()@([^%s@]*)$")
  if start and (start == 1 or before:sub(start - 1, start - 1):match("%s")) then
    return "file", start, prefix
  end
  if row == 1 then
    local p = before:match("^/([%w_%-:%.]*)$")
    if p then
      return "command", 1, p
    end
  end
  return nil, nil, nil
end

--- Completion items for `kind` ("file" or "command") and the typed prefix.
---@param kind string
---@param prefix string
---@param cb fun(items: table[])
function M.items(kind, prefix, cb)
  local s = session()
  local cfg = config.get().complete
  if kind == "command" then
    local out = {}
    if s and cfg.commands then
      for _, c in ipairs(s:capabilities().commands or {}) do
        -- A name with control characters (a newline) cannot be typed
        -- back: it is not offered. The menu text is shown on one line.
        local name = type(c.name) == "string" and c.name or nil
        if name and not text.has_control(name) and name:sub(1, #prefix) == prefix then
          out[#out + 1] = {
            word = "/" .. name,
            abbr = "/" .. name,
            menu = c.description and text.one_line(c.description, 80) or nil,
            kind = "command",
          }
        end
      end
    end
    cb(out)
    return
  end
  if kind ~= "file" or not s or not cfg.files then
    cb({})
    return
  end
  client.call("fs/search", {
    session_id = s.id,
    kind = "files",
    query = prefix,
    limit = cfg.limit or 50,
  }, function(err, result)
    if err then
      cb({})
      return
    end
    local out = {}
    for _, m in ipairs((result and result.matches) or {}) do
      -- A path with control characters (a newline in a file name) would
      -- break the prompt's text and the mention: it is not offered.
      if type(m.path) == "string" and not text.has_control(m.path) then
        out[#out + 1] = {
          word = "@" .. m.path,
          abbr = m.path,
          menu = "file",
          kind = "file",
          user_data = FILE_TAG .. m.path,
        }
      end
    end
    cb(out)
  end)
end

--- Called when a completion is accepted: a file item becomes a reference.
---@param item table v:completed_item
function M.on_done(item)
  if type(item) ~= "table" then
    return
  end
  local data = item.user_data
  if type(data) == "string" and data:sub(1, #FILE_TAG) == FILE_TAG then
    require("agentcode.ui.prompt").add_mention(data:sub(#FILE_TAG + 1))
  end
end

local timer
local generation = 0

--- Looks at the text before the cursor and, after a short pause, offers
--- completions.
---@param buf integer
function M.trigger(buf)
  if api.nvim_get_current_buf() ~= buf then
    return
  end
  local row, col = unpack(api.nvim_win_get_cursor(0))
  local line = api.nvim_get_current_line()
  local kind, start, prefix = M.context(line, col, row)
  generation = generation + 1
  local gen = generation
  if not kind then
    return
  end
  if not timer then
    timer = uv.new_timer()
  end
  local function run()
    if gen ~= generation then
      return
    end
    M.items(kind, prefix, function(items)
      if gen ~= generation or #items == 0 then
        return
      end
      if api.nvim_get_current_buf() ~= buf or not vim.fn.mode():match("^i") then
        return
      end
      vim.fn.complete(start, items)
    end)
  end
  if timer then
    timer:stop()
    timer:start(config.get().complete.debounce_ms or 60, 0, vim.schedule_wrap(run))
  else
    vim.schedule(run)
  end
end

--- Sets up completion in the prompt buffer.
---@param buf integer
function M.attach(buf)
  pcall(api.nvim_set_option_value, "completeopt", "menuone,noinsert,noselect", { buf = buf })
  local group = api.nvim_create_augroup("agentcode.complete." .. buf, { clear = true })
  api.nvim_create_autocmd({ "TextChangedI", "TextChangedP" }, {
    group = group,
    buffer = buf,
    callback = function()
      M.trigger(buf)
    end,
  })
  api.nvim_create_autocmd("CompleteDone", {
    group = group,
    buffer = buf,
    callback = function()
      M.on_done(vim.v.completed_item)
    end,
  })
end

return M
