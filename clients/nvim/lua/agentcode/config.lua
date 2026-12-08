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
---@field statusline {percent: string}
---@field picker string
---@field review {quickfix: boolean, open_quickfix: boolean, reload: boolean}
---@field startup {reopen: string|false}
---@field complete {files: boolean, commands: boolean, limit: integer, debounce_ms: integer}
---@field usage {since: string}
---@field pr_register string|false the register :AgentCode pr puts the address in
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
    attachments = "ga",
    -- both buffers
    stop = "<C-c>",
    -- usage window
    usage_open = "<CR>",
    usage_back = "-",
    usage_refresh = "R",
    close = "q",
  },
  -- The statusline component's percent sign (see :h agentcode-statusline).
  statusline = { percent = "％" },
  -- "auto" (Telescope, fzf-lua or snacks.nvim when installed, else
  -- vim.ui.select), or one of "builtin", "telescope", "fzf-lua", "snacks".
  picker = "auto",
  review = {
    quickfix = true, -- changed files go to the quickfix list after a turn
    open_quickfix = false, -- and the quickfix window opens
    reload = true, -- reload buffers the agent changed (never unsaved ones)
  },
  -- Offer to reopen the project's most recent session when Neovim starts:
  -- false (the default), or "ask". Off by default because the question
  -- would also appear when Neovim is opened for a commit message or with
  -- file arguments. When on, it only asks if a server is already running.
  startup = { reopen = false },
  complete = {
    files = true, -- `@` completes project files in the prompt
    commands = true, -- `/` at the start of the prompt completes slash commands
    limit = 50,
    debounce_ms = 60,
  },
  -- How far back :AgentCode usage looks by default: "7d", "30d", "all".
  usage = { since = "30d" },
  -- The register :AgentCode pr puts the pull request's address in; false
  -- for none.
  pr_register = '"',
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
