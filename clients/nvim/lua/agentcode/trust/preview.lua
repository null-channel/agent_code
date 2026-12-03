-- The text of `:AgentCode trust` and `:AgentCode project`: what trusting a
-- project would load (the `project/config` answer), for a person to read
-- before deciding.
--
-- Every value that comes from the project's files (ids, names,
-- descriptions, paths, commands, URLs, variable names, problem messages)
-- is untrusted. Each goes through agentcode.text.one_line, so it stays on
-- the line of the label in front of it: a newline shows as ⏎, escape
-- sequences and direction overrides as visible symbols, and no value can
-- start a line of its own that reads like part of this listing. Nothing is
-- cut: a long value makes a long line, which the window wraps.
--
-- Problems come first and are marked, because some of them are settings
-- that change what runs and are not shown as a command line.

local text = require("agentcode.text")

local M = {}

--- One untrusted value, inert on one line, never shortened.
---@param s any
---@return string
local function u(s)
  return text.one_line(s)
end
M.value = u

--- One command-line argument as a shell would need it to mean the same
--- word: plain words as they are, anything else in single quotes, so an
--- argument holding spaces cannot read as several. Raw: for text made
--- visible later, once (a notification).
---@param arg any
---@return string
function M.quote(arg)
  local s = tostring(arg)
  if s ~= "" and s:match("^[%w@%%+=:,./_-]+$") then
    return s
  end
  return "'" .. s:gsub("'", "'\\''") .. "'"
end

--- M.quote, made inert.
---@param arg any
---@return string
function M.arg(arg)
  return u(M.quote(arg))
end

--- A command line, program first, each argument quoted when needed.
---@param args string[]
---@return string
function M.command(args)
  local out = {}
  for i, a in ipairs(args) do
    out[i] = M.arg(a)
  end
  return table.concat(out, " ")
end

local function list(names)
  local out = {}
  for i, n in ipairs(names or {}) do
    out[i] = "`" .. u(n) .. "`"
  end
  return table.concat(out, ", ")
end

local ORIGIN = {
  built_in = "the built-in agent",
  user = "your own agent (your configuration)",
  project = "a project agent",
}

--- Where a replaced agent comes from, as a phrase.
---@param origin string
---@return string
function M.origin_phrase(origin)
  return ORIGIN[origin] or ("an agent (" .. u(origin) .. ")")
end

---@class agentcode.TrustPreview
---@field lines string[]
---@field problems integer[] 1-based line numbers to show as problems

--- Every problem: those about the configuration as a whole and every file
--- that cannot be read.
---@param cfg table a ProjectConfigResult
---@return {message: string, file: string|nil, key: string|nil}[]
function M.problems(cfg)
  local out = {}
  for _, f in ipairs(cfg.files or {}) do
    if f.problem then
      out[#out + 1] = {
        message = "this file cannot be read, so trusting would not load it: "
          .. tostring(f.problem),
        file = f.path,
      }
    end
  end
  for _, p in ipairs(cfg.problems or {}) do
    out[#out + 1] = { message = p.message, file = p.file, key = p.key }
  end
  return out
end

--- The preview of a project's configuration.
---@param project table|nil the Project (name, root, trusted)
---@param cfg table the ProjectConfigResult
---@return agentcode.TrustPreview
function M.render(project, cfg)
  project = project or {}
  cfg = cfg or {}
  local lines, marked = {}, {}
  local function add(s)
    lines[#lines + 1] = s
  end
  local function problem(s)
    add(s)
    marked[#marked + 1] = #lines
  end

  add("# What trusting this project would load")
  add("")
  add("Project: " .. u(project.name or "?"))
  add("Root: " .. u(project.root or "?"))
  if cfg.trusted then
    add("Trusted: yes. Its own configuration (.agentcode/) is loaded.")
  else
    add("Trusted: no. Its own configuration (.agentcode/) is ignored until you trust it.")
  end
  local files, agents, servers = cfg.files or {}, cfg.agents or {}, cfg.mcp_servers or {}
  local problems = M.problems(cfg)
  local commands = 0
  for _, a in ipairs(agents) do
    if a.command then
      commands = commands + 1
    end
  end
  for _, s in ipairs(servers) do
    if s.command or s.url then
      commands = commands + 1
    end
  end
  add(
    string.format(
      "Defines: %d file(s), %d agent(s), %d MCP server(s); %d command line(s) or URL(s); %d problem(s).",
      #files,
      #agents,
      #servers,
      commands,
      #problems
    )
  )
  local rules = require("agentcode.trust.rules")
  local agent_rules = 0
  for _, a in ipairs(agents) do
    agent_rules = agent_rules + #(type(a.rules) == "table" and a.rules or {})
  end
  add(
    string.format(
      "Permission rules: %d in the project's own rules, %d in its agents' own rules.",
      #(cfg.permission_rules or {}),
      agent_rules
    )
  )
  local function summary()
    for _, s in ipairs(rules.summary(cfg)) do
      if s[2] then
        problem(s[1])
      else
        add(s[1])
      end
    end
  end
  summary()
  add("Nothing here is shortened or folded: long lines wrap and long lists are listed")
  add("in full; the window scrolls (G goes to the end). Text from the files is shown as")
  add("written, with control characters as symbols and line breaks as ⏎.")
  add("Values of environment variables and headers are never shown, only their names.")

  if #problems > 0 then
    add("")
    problem(string.format("## !! Problems (%d): read these first", #problems))
    problem("!! Some are settings that change what runs and are not shown as a command line.")
    for _, p in ipairs(problems) do
      problem("!! " .. u(p.message))
      if p.file or p.key then
        local where = {}
        if p.file then
          where[#where + 1] = "file: " .. u(p.file)
        end
        if p.key then
          where[#where + 1] = "key: " .. u(p.key)
        end
        problem("     " .. table.concat(where, "  "))
      end
    end
  end

  -- What agents may do without asking, before what defines them.
  rules.render(cfg, add, problem)

  add("")
  add(string.format("## Files (%d)", #files))
  if #files == 0 then
    add("  none: trusting loads nothing now; files added under .agentcode/ later would be loaded")
  end
  for _, f in ipairs(files) do
    local line = "  " .. u(f.path) .. "  (" .. u(f.kind or "?") .. ")"
    if f.problem then
      problem(line .. "  !! cannot be read: " .. u(f.problem))
    else
      add(line)
    end
  end

  add("")
  add(string.format("## Agents (%d)", #agents))
  if #agents == 0 then
    add("  none")
  end
  for _, a in ipairs(agents) do
    add("- agent `" .. u(a.id) .. "`  (defined in " .. u(a.file or "?") .. ")")
    add(
      "    driver: "
        .. (a.driver and u(a.driver) or "none named; it takes the driver of the agent it replaces")
    )
    -- What runs comes right after the driver; free text (name,
    -- description) comes last, so no long or padded value can push the
    -- command line out of view or wrap into a fake one above it.
    if a.command then
      add("    runs: " .. M.command(a.command))
    else
      add("    runs: the driver's own program (no command line set)")
    end
    if a.env and #a.env > 0 then
      add("    sets environment variables: " .. list(a.env) .. " (values not shown)")
    end
    if a.model then
      add("    model: " .. u(a.model))
    end
    if a.permission_mode then
      add("    permission mode: " .. u(a.permission_mode))
    end
    -- Its own rules and the warning for a mode that does not ask.
    rules.render_agent(a, add, problem, cfg)
    if a.mcp and #a.mcp > 0 then
      add("    MCP servers: " .. list(a.mcp))
    end
    if a.replaces then
      add(
        "    replaces "
          .. M.origin_phrase(a.replaces)
          .. " `"
          .. u(a.id)
          .. "` whenever this project is used"
      )
    else
      add("    a new agent: replaces nothing")
    end
    if a.name then
      add("    name: " .. u(a.name))
    end
    if a.description then
      add("    description: " .. u(a.description))
    end
  end

  add("")
  add(string.format("## MCP servers (%d)", #servers))
  if #servers == 0 then
    add("  none")
  end
  for _, s in ipairs(servers) do
    add(
      "- MCP server `"
        .. u(s.name)
        .. "`  ("
        .. u(s.transport or "?")
        .. ", defined in "
        .. u(s.file or "?")
        .. ")"
    )
    if s.command then
      add("    runs: " .. M.command(s.command))
    end
    if s.cwd then
      add("    in directory: " .. u(s.cwd))
    end
    if s.url then
      add("    connects to: " .. u(s.url))
    end
    if s.env and #s.env > 0 then
      add("    sets environment variables: " .. list(s.env) .. " (values not shown)")
    end
    if s.headers and #s.headers > 0 then
      add("    sends headers: " .. list(s.headers) .. " (values not shown)")
    end
    if s.replaces then
      add("    replaces your own MCP server `" .. u(s.name) .. "` whenever this project is used")
    end
  end

  -- The counts again, right above the question.
  add("")
  add("## Summary")
  summary()
  return { lines = lines, problems = marked }
end

--- What `cfg` defines, without the trusted flag: two answers with the same
--- content describe the same files.
---@param cfg table
---@return table
function M.content(cfg)
  cfg = cfg or {}
  return {
    files = cfg.files or {},
    agents = cfg.agents or {},
    mcp_servers = cfg.mcp_servers or {},
    problems = cfg.problems or {},
    permission_rules = cfg.permission_rules or {},
  }
end

--- The answer's digest of what trusting would load, or nil from a server
--- that sends none.
---@param cfg table|nil
---@return string|nil
function M.digest(cfg)
  local d = type(cfg) == "table" and cfg.digest or nil
  if type(d) == "string" and d ~= "" then
    return d
  end
  return nil
end

--- True when two `project/config` answers define the same. When both carry
--- a digest, the digests must match too: it covers what the answer does
--- not show (values of variables, every byte of the files).
---@param a table
---@param b table
---@return boolean
function M.same(a, b)
  local da, db = M.digest(a), M.digest(b)
  if da and db and da ~= db then
    return false
  end
  return vim.deep_equal(M.content(a), M.content(b))
end

return M
