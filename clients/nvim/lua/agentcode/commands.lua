-- `:AgentCode [subcommand] [args]`. Subcommands live in a table so the next
-- package adds its own (`diff`, `revert`, `usage`, `model`, `mode`, ...) with
-- `register` instead of editing a dispatcher.

local M = {}

local function notify(msg, level)
  vim.notify("agentcode: " .. msg, level or vim.log.levels.INFO)
end

---@class agentcode.Subcommand
---@field run fun(args: string[], opts: table) opts are the user command's
---@field complete (fun(arglead: string): string[])|nil
---@field desc string|nil

---@type table<string, agentcode.Subcommand>
M.subcommands = {}

--- Adds or replaces a subcommand.
---@param name string
---@param spec agentcode.Subcommand
function M.register(name, spec)
  M.subcommands[name] = spec
end

--- Runs `:AgentCode` with the user command's opts.
---@param opts table
function M.run(opts)
  local args = vim.deepcopy(opts.fargs or {})
  local name = table.remove(args, 1)
  if not name then
    require("agentcode").toggle()
    return
  end
  local spec = M.subcommands[name]
  if not spec then
    notify("unknown subcommand: " .. name, vim.log.levels.ERROR)
    return
  end
  spec.run(args, opts)
end

--- Completion for `:AgentCode`.
---@param arglead string
---@param cmdline string
---@return string[]
function M.complete(arglead, cmdline)
  local words = vim.split(vim.trim(cmdline), "%s+")
  local typing_first = #words == 1 or (#words == 2 and arglead ~= "")
  -- With a range the first word is "'<,'>AgentCode"; the count stays the same.
  if typing_first then
    local out = {}
    for name in pairs(M.subcommands) do
      if name:sub(1, #arglead) == arglead then
        out[#out + 1] = name
      end
    end
    table.sort(out)
    return out
  end
  local spec = M.subcommands[words[2]]
  if spec and spec.complete then
    return spec.complete(arglead)
  end
  return {}
end

local function ac()
  return require("agentcode")
end

M.register("new", {
  desc = "New session in the current project: new [agent]",
  run = function(args)
    ac().new(args[1])
  end,
})

M.register("ask", {
  desc = "Send a prompt; with a range, include the selection: ask [text]",
  run = function(args, opts)
    local range
    if opts.range and opts.range > 0 then
      range = { opts.line1, opts.line2 }
    end
    ac().ask(table.concat(args, " "), range)
  end,
})

M.register("stop", {
  desc = "Interrupt the running turn",
  run = function()
    ac().stop()
  end,
})

M.register("respond", {
  desc = "Answer the open request",
  run = function()
    ac().respond()
  end,
})

M.register("sessions", {
  desc = "Pick a session",
  run = function()
    ac().pick_session()
  end,
})

M.register("agent", {
  desc = "Pick the agent for new sessions",
  run = function()
    ac().pick_agent()
  end,
})

M.register("connect", {
  desc = "Restart the bridge, for another server: connect [server]",
  run = function(args)
    ac().connect(args[1])
  end,
})

M.register("toggle", {
  desc = "Toggle the panel",
  run = function()
    ac().toggle()
  end,
})

return M
