-- Configuration: defaults and the values given to setup().

local M = {}

---@class agentcode.Config
---@field bridge {cmd: string[]} the bridge command; the server argument is added to it
---@field server string|nil a server name from servers.toml, passed as `--server`
---@field default_agent string|nil the agent for new sessions; asked for when nil
---@field panel {position: string, width: number, height: number, prompt_height: integer}
---@field request_timeout_ms integer
---@field flush_ms integer how often streamed text is drawn (about 30 times a second)
---@field history_size integer prompt history entries kept
---@field icons table<string, string> one icon per tool kind, plus `default`
---@field status_icons table<string, string> per item status
---@field keys table<string, string|false> buffer-local keys; false to disable one
M.defaults = {
  bridge = { cmd = { "agentcode", "connect", "--stdio" } },
  server = nil,
  default_agent = nil,
  panel = { position = "right", width = 0.4, height = 0.4, prompt_height = 8 },
  request_timeout_ms = 30000,
  flush_ms = 33,
  history_size = 100,
  icons = {
    read = "▸",
    edit = "✎",
    delete = "✗",
    move = "⇄",
    search = "⌕",
    execute = "$",
    fetch = "⇣",
    think = "∴",
    subagent = "◆",
    mcp = "⚙",
    other = "•",
    default = "•",
  },
  status_icons = {
    in_progress = "…",
    completed = "✓",
    failed = "✗",
    cancelled = "⊘",
  },
  keys = {
    -- permission answers, bound only when an open request offers the kind
    allow_once = "a",
    allow_session = "s",
    allow_always = "A",
    deny = "d",
    deny_always = "D",
    -- any open request
    respond = "r",
    decline = "x",
    -- session buffer
    older = "gO",
    -- prompt buffer
    send = "<CR>",
    send_any_mode = "<C-s>",
    history_prev = "<C-p>",
    history_next = "<C-n>",
    -- both buffers
    stop = "<C-c>",
  },
}

---@type agentcode.Config
M.values = vim.deepcopy(M.defaults)

---@param opts table|nil
function M.set(opts)
  M.values = vim.tbl_deep_extend("force", vim.deepcopy(M.defaults), opts or {})
  -- A list given in opts replaces the default list instead of merging.
  if opts and opts.bridge and opts.bridge.cmd then
    M.values.bridge.cmd = vim.deepcopy(opts.bridge.cmd)
  end
end

---@return agentcode.Config
function M.get()
  return M.values
end

--- The bridge command with the server argument, if any.
---@return string[]
function M.bridge_cmd()
  local cmd = vim.deepcopy(M.values.bridge.cmd)
  if M.values.server and M.values.server ~= "" then
    vim.list_extend(cmd, { "--server", M.values.server })
  end
  return cmd
end

return M
