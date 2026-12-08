-- `:AgentCode [subcommand] [args]`. Subcommands live in a table; add your own
-- with `require("agentcode.commands").register(name, spec)`.

local M = {}

local function notify(msg, level)
  require("agentcode.text").notify(msg, level)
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
  desc = "New session in the current project: new [agent] [on=<computer>]",
  run = function(args)
    local agent, on = require("agentcode.run_on").parse(args)
    ac().new(agent, nil, on and { on = on } or nil)
  end,
  complete = function(arglead)
    return M.filter(require("agentcode.run_on").candidates(), arglead)
  end,
})

--- Candidates starting with `arglead`.
---@param list string[]
---@param arglead string
---@return string[]
local function filter(list, arglead)
  local out = {}
  local text = require("agentcode.text")
  for _, v in ipairs(list) do
    -- Some candidates come from the server (option keys, values): one with
    -- control characters is never put on the command line.
    v = tostring(v)
    if v:sub(1, #arglead) == arglead and not text.has_control(v) then
      out[#out + 1] = v
    end
  end
  return out
end
M.filter = filter

local function current()
  return require("agentcode.sessions").current()
end

local function turns(arglead)
  return filter(require("agentcode.ui.review").turn_numbers(current()), arglead)
end

M.register("ask", {
  desc = "Send a prompt; with a range, include the selection: ask [--diagnostics] [--quickfix] [text]",
  run = function(args, opts)
    local range
    if opts.range and opts.range > 0 then
      range = { opts.line1, opts.line2 }
    end
    local flags = {}
    while args[1] == "--diagnostics" or args[1] == "--quickfix" do
      flags[table.remove(args, 1):sub(3)] = true
    end
    ac().ask(table.concat(args, " "), range, flags)
  end,
  complete = function(arglead)
    return filter({ "--diagnostics", "--quickfix" }, arglead)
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
  desc = "Pick a session: sessions [all|manage]",
  run = function(args)
    if args[1] == "manage" then
      ac().manage_sessions()
    else
      ac().pick_session({ archived = args[1] == "all" })
    end
  end,
  complete = function(arglead)
    return filter({ "all", "manage" }, arglead)
  end,
})

M.register("rename", {
  desc = "Rename the current session: rename [title]",
  run = function(args)
    local title = table.concat(args, " ")
    ac().rename(title ~= "" and title or nil)
  end,
})

M.register("archive", {
  desc = "Archive the current session",
  run = function()
    local s = current()
    if not s then
      return notify("no session")
    end
    require("agentcode.manage").archive(s.id, true)
  end,
})

M.register("delete", {
  desc = "Delete the current session (asks first)",
  run = function()
    local s = current()
    if not s then
      return notify("no session")
    end
    local title = s.state.session and s.state.session.title
    require("agentcode.manage").delete(s.id, { title = title })
  end,
})

M.register("fork", {
  desc = "Fork the current session after a turn: fork [turn]",
  run = function(args)
    ac().fork(args[1])
  end,
  complete = turns,
})

for name, key in pairs({ model = "model", effort = "effort", mode = "permission_mode" }) do
  M.register(name, {
    desc = "Set the session's "
      .. (key == "permission_mode" and "permission mode" or key)
      .. ": "
      .. name
      .. " [value]",
    run = function(args)
      ac().set_config(key, args[1])
    end,
    complete = function(arglead)
      return filter(require("agentcode.switch").complete(key), arglead)
    end,
  })
end

M.register("config", {
  desc = "Set any option the session offers: config <key> [value]",
  run = function(args)
    if not args[1] then
      return notify("config: which key?", vim.log.levels.WARN)
    end
    ac().set_config(args[1], args[2])
  end,
  complete = function(arglead)
    local s = current()
    local keys = { "permission_mode" }
    for _, o in ipairs(s and s:capabilities().config or {}) do
      keys[#keys + 1] = o.key
    end
    return filter(keys, arglead)
  end,
})

M.register("diff", {
  desc = "Compare the file with a checkpoint: diff [turn|--session|--disk]",
  run = function(args)
    local a = args[1]
    if a == "--session" then
      ac().diff({ since_start = true })
    elseif a == "--disk" then
      ac().diff({ disk = true })
    else
      ac().diff({ turn = a })
    end
  end,
  complete = function(arglead)
    local out = filter({ "--session", "--disk" }, arglead)
    vim.list_extend(out, turns(arglead))
    return out
  end,
})

M.register("revert", {
  desc = "Restore files to before a turn (shows what changes, then asks): revert [turn]",
  run = function(args)
    ac().revert(args[1])
  end,
  complete = turns,
})

M.register("usage", {
  desc = "Usage: this session and totals by day, agent, model, project: usage [7d|30d|all]",
  run = function(args)
    ac().usage(args[1])
  end,
  complete = function(arglead)
    return filter({ "7d", "30d", "90d", "all" }, arglead)
  end,
})

M.register("telemetry", {
  desc = "Telemetry: status, what the next report holds, the log; on/off asks first",
  run = function(args)
    require("agentcode.telemetry").command(args[1])
  end,
  complete = function(arglead)
    return filter({ "status", "preview", "log", "on", "off" }, arglead)
  end,
})

M.register("attachments", {
  desc = "Remove what is attached to the next prompt",
  run = function()
    require("agentcode.ui.prompt").manage_attachments()
  end,
})

M.register("agent", {
  desc = "Pick the agent for new sessions",
  run = function()
    ac().pick_agent()
  end,
})

M.register("trust", {
  desc = "Show what trusting this project loads, then ask (No by default)",
  run = function()
    ac().trust()
  end,
})

M.register("untrust", {
  desc = "Stop trusting this project's own configuration (asks first)",
  run = function()
    ac().untrust()
  end,
})

M.register("project", {
  desc = "This project's trust and what trusting it would load",
  run = function()
    ac().project()
  end,
})

M.register("push", {
  desc = "Commit the session's changes and push its branch: push [message]",
  run = function(args)
    require("agentcode.push").push(table.concat(args, " "))
  end,
})

M.register("pr", {
  desc = "Push, then open a pull request for the session's branch (or find it): pr [title]",
  run = function(args)
    require("agentcode.push").pull_request(table.concat(args, " "))
  end,
})

M.register("autopush", {
  desc = "Push after every turn of the current session: autopush [on|off]",
  run = function(args)
    require("agentcode.push").autopush(args[1])
  end,
  complete = function(arglead)
    return filter({ "on", "off" }, arglead)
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
