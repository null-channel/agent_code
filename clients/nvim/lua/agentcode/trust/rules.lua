-- The permission rules of a project's configuration, for the trust
-- preview: the rules its configuration file sets (`permission_rules` of
-- `project/config`), and each agent's own rules (`agents[].rules`) with the
-- agent's default permission mode.
--
-- An `allow` rule lets an agent act without asking, so allow rules come
-- first, under a heading that says so, marked like problems. A rule with
-- an effect this plugin does not know (from a newer server) comes next,
-- marked too, never counted as ask or deny and never under a heading that
-- makes it look harmless. Ask and deny rules follow. Each rule is one line:
-- its effect, its action and its resource, the resource last and in
-- backquotes, so nothing after it on the line can be faked. Every value
-- goes through agentcode.text.one_line (trust.preview.value): a newline, an
-- escape sequence or an invisible character in a glob shows as a symbol,
-- never as a line of its own. Nothing is folded or cut: every rule is
-- listed, and a long list scrolls.
--
-- An agent whose default permission mode is full access or auto does not
-- ask at all, so it is marked with a warning. An agent from an older
-- server carries only a yes-or-no flag (`permission_rules`): the preview
-- then says its rules cannot be listed and names its file.

local preview = require("agentcode.trust.preview")

local M = {}

--- `list` split into allow rules, ask and deny rules, and rules with an
--- effect this plugin does not know, each in order and each with its
--- 1-based place in `list` (`n`). An unknown effect is taken for neither:
--- it may widen what an agent does as much as an allow. An entry that is
--- not a rule at all counts as an unknown one, so nothing is left out.
---@param list table[]|nil
---@return table[] allow, table[] other, table[] unknown
function M.split_list(list)
  local allow, other, unknown = {}, {}, {}
  for i, r in ipairs(type(list) == "table" and list or {}) do
    local entry = { n = i, rule = type(r) == "table" and r or {} }
    local effect = entry.rule.effect
    if effect == "allow" then
      allow[#allow + 1] = entry
    elseif effect == "ask" or effect == "deny" then
      other[#other + 1] = entry
    else
      unknown[#unknown + 1] = entry
    end
  end
  return allow, other, unknown
end

local function rules_of(list)
  local allow, other, unknown = M.split_list(list)
  local function plain(entries)
    local out = {}
    for i, e in ipairs(entries) do
      out[i] = e.rule
    end
    return out
  end
  return plain(allow), plain(other), plain(unknown)
end

--- The project's own rules of `cfg` (its configuration file), split into
--- allow rules, ask and deny rules, and rules with an unknown effect.
---@param cfg table a ProjectConfigResult
---@return table[] allow, table[] other, table[] unknown
function M.split(cfg)
  return rules_of((cfg or {}).permission_rules)
end

-- What a default permission mode removes, when it removes asking.
M.MODE_WARNING = {
  full_access = "it defaults to full access: it acts without asking you, whatever the rules say",
  auto = "it defaults to auto: its own harness decides what it does without asking you",
}

-- The permission modes this plugin knows (PermissionMode in ac-protocol).
local KNOWN_MODES =
  { ask = true, accept_edits = true, plan = true, auto = true, full_access = true }

--- The warning for an agent's default permission mode: one for full
--- access and auto, which do not ask, and one for a mode this plugin does
--- not know. Nil for none.
---@param mode any
---@return string|nil
function M.mode_warning(mode)
  if mode == nil or mode == vim.NIL then
    return nil
  end
  if M.MODE_WARNING[mode] then
    return M.MODE_WARNING[mode]
  end
  if not KNOWN_MODES[mode] then
    return "`"
      .. preview.value(mode)
      .. "` is a permission mode this editor does not know: what it lets the agent do without asking is up to its driver"
  end
  return nil
end

--- True when the server left rules of agent `a` out of `a.rules` because
--- it cannot read them. The server says so itself (`rules_incomplete`); a
--- server from before that flag only names them among the problems (a
--- problem about the agent's file and its `permissions` key, or
--- `agents.<id>.permissions` in the configuration file). Its other rules
--- are still listed.
---@param cfg table|nil a ProjectConfigResult
---@param a table a ProjectConfigAgent
---@return boolean
function M.partial(cfg, a)
  if a.rules_incomplete == true then
    return true
  end
  local problems = type(cfg) == "table" and cfg.problems or nil
  if type(problems) ~= "table" or a.file == nil then
    return false
  end
  for _, p in ipairs(problems) do
    if type(p) == "table" and p.file == a.file and type(p.key) == "string" then
      if p.key == "permissions" or p.key:sub(-#".permissions") == ".permissions" then
        return true
      end
    end
  end
  return false
end

--- True when an agent carries rules the preview cannot list: an older
--- server sends only the flag, and a rule that cannot be read is left out
--- (and named among the problems, see M.partial when `cfg` is given).
---@param a table a ProjectConfigAgent
---@param cfg table|nil a ProjectConfigResult
---@return boolean
function M.unlisted(a, cfg)
  local rules = type(a.rules) == "table" and a.rules or {}
  return (a.permission_rules == true and #rules == 0) or M.partial(cfg, a)
end

---@class agentcode.TrustCounts
---@field own integer allow rules in the project's own rules
---@field agents integer allow rules in its agents' own rules
---@field allow integer own + agents
---@field open integer agents whose default mode is full access or auto
---@field unknown integer rules (the project's and its agents') with an unknown effect
---@field unlisted integer agents with rules this preview cannot list
---@field odd_mode integer agents whose default mode this plugin does not know

--- What the summary counts.
---@param cfg table a ProjectConfigResult
---@return agentcode.TrustCounts
function M.counts(cfg)
  cfg = cfg or {}
  local own, _, own_unknown = M.split_list(cfg.permission_rules)
  local c = { own = #own, agents = 0, open = 0, unknown = #own_unknown, unlisted = 0, odd_mode = 0 }
  for _, a in ipairs(cfg.agents or {}) do
    if type(a) == "table" then
      local allow, _, unknown = M.split_list(a.rules)
      c.agents = c.agents + #allow
      c.unknown = c.unknown + #unknown
      if M.MODE_WARNING[a.permission_mode] then
        c.open = c.open + 1
      elseif M.mode_warning(a.permission_mode) then
        c.odd_mode = c.odd_mode + 1
      end
      if M.unlisted(a, cfg) then
        c.unlisted = c.unlisted + 1
      end
    end
  end
  c.allow = c.own + c.agents
  return c
end

--- The number of allow rules in `cfg`: the project's own and its agents'.
---@param cfg table
---@return integer
function M.allow_count(cfg)
  return M.counts(cfg).allow
end

--- The summary of `cfg` as lines: the first true, then what each count
--- means. `true` in the second value of each pair marks a line to show
--- like a problem.
---@param cfg table
---@return {[1]: string, [2]: boolean}[]
function M.summary(cfg)
  local c = M.counts(cfg)
  local out = {
    {
      string.format(
        "Allow rules, which let an agent act without asking you: %d (%d in the project's own rules, %d in its agents' own rules).",
        c.allow,
        c.own,
        c.agents
      ),
      c.allow > 0,
    },
    {
      string.format(
        "Agents that default to full access or auto, which act without asking you: %d.",
        c.open
      ),
      c.open > 0,
    },
  }
  if c.unknown > 0 then
    out[#out + 1] = {
      string.format(
        "Rules with an effect this editor does not know, which may act without asking: %d.",
        c.unknown
      ),
      true,
    }
  end
  if c.odd_mode > 0 then
    out[#out + 1] = {
      string.format(
        "Agents with a permission mode this editor does not know, which may act without asking: %d.",
        c.odd_mode
      ),
      true,
    }
  end
  if c.unlisted > 0 then
    out[#out + 1] = {
      string.format(
        "Agents with permission rules that cannot be listed here: %d (read their files).",
        c.unlisted
      ),
      true,
    }
  end
  return out
end

--- The counts for the question, short (a prompt may be cut to the
--- screen's width, so the counts come first and the words are few). Empty
--- when there is nothing to count.
---@param cfg table
---@return string
function M.question_counts(cfg)
  local c = M.counts(cfg)
  local parts = {}
  if c.allow > 0 then
    parts[#parts + 1] = string.format(
      "%d allow rule(s) would let agents act without asking (%d project, %d agents' own)",
      c.allow,
      c.own,
      c.agents
    )
  end
  if c.open > 0 then
    parts[#parts + 1] =
      string.format("%d agent(s) default to full access or auto and do not ask", c.open)
  end
  if c.unknown > 0 then
    parts[#parts + 1] = string.format("%d rule(s) with an unknown effect", c.unknown)
  end
  if c.odd_mode > 0 then
    parts[#parts + 1] = string.format("%d agent(s) with an unknown permission mode", c.odd_mode)
  end
  if c.unlisted > 0 then
    parts[#parts + 1] = string.format("%d agent(s) with rules not listed", c.unlisted)
  end
  if #parts == 0 then
    return ""
  end
  return table.concat(parts, "; ") .. ". "
end

--- One rule's line: effect, action, then the resource exactly.
---@param r table a ProjectConfigRule
---@param prefix string|nil before the effect (default three spaces)
---@return string
function M.line(r, prefix)
  local u = preview.value
  return (prefix or "   ")
    .. u(r.effect or "?")
    .. "  "
    .. u(r.action or "?")
    .. "  `"
    .. u(r.resource or "")
    .. "`"
end

--- The files that set `rules`, in order, each once.
local function files(rules)
  local seen, out = {}, {}
  for _, r in ipairs(rules) do
    local f = r.file or "?"
    if not seen[f] then
      seen[f] = true
      out[#out + 1] = preview.value(f)
    end
  end
  return table.concat(out, ", ")
end

--- Appends the project's rules section through `add(line)` and
--- `mark(line)` (a line shown like a problem).
---@param cfg table a ProjectConfigResult
---@param add fun(line: string)
---@param mark fun(line: string)
function M.render(cfg, add, mark)
  local allow, other, unknown = M.split(cfg)
  add("")
  if #allow == 0 and #other == 0 and #unknown == 0 then
    add("## Permission rules (0)")
    add("  none in the project's own configuration file (each agent's own are listed under it)")
    return
  end
  if #allow > 0 then
    mark(string.format("## !! Allow rules (%d): these let an agent act without asking you", #allow))
    mark("!! Once trusted, agents in this project whose driver applies permission rules")
    mark("!! may do each of these without asking (effect, action, then what it matches):")
    for _, r in ipairs(allow) do
      mark(M.line(r))
    end
    add("   set in: " .. files(allow))
  end
  if #unknown > 0 then
    if #allow > 0 then
      add("")
    end
    mark(
      string.format(
        "## !! Rules with an effect this editor does not know (%d): they may let an agent act without asking",
        #unknown
      )
    )
    for _, r in ipairs(unknown) do
      mark(M.line(r))
    end
    add("   set in: " .. files(unknown))
  end
  if #other > 0 then
    if #allow > 0 or #unknown > 0 then
      add("")
    end
    add(string.format("## Ask and deny rules (%d): these ask you first or refuse", #other))
    for _, r in ipairs(other) do
      add(M.line(r))
    end
    add("   set in: " .. files(other))
  end
end

-- An agent with more rules than this says where its list ends.
M.LONG = 10

--- Appends what an agent's own permissions allow: its default mode's
--- warning, then its own rules, allow first (marked, as acting without
--- asking), then those with an unknown effect (marked), then ask and deny.
--- Each rule carries its number in the agent's order, since the last rule
--- that matches decides. From an older server, which sends only the flag,
--- says that its rules cannot be listed and names its file; when the
--- server left out rules it cannot read (M.partial), says so too.
---@param a table a ProjectConfigAgent
---@param add fun(line: string)
---@param mark fun(line: string)
---@param cfg table|nil the ProjectConfigResult `a` comes from (its problems)
function M.render_agent(a, add, mark, cfg)
  local u = preview.value
  local warning = M.mode_warning(a.permission_mode)
  if warning then
    mark("    !! WARNING: " .. warning)
  end
  local list = type(a.rules) == "table" and a.rules or {}
  local partial = M.partial(cfg, a)
  if #list == 0 then
    if M.unlisted(a, cfg) then
      mark("    !! has permission rules (they allow, ask for or deny actions) that cannot be")
      mark(
        "    !! listed here: this server does not send them, or they cannot be read. Read its file: "
          .. u(a.file or "?")
      )
    else
      add("    its own permission rules: none")
    end
    return
  end
  local allow, other, unknown = M.split_list(list)
  if partial then
    mark(
      string.format(
        "    !! its own permission rules: %d listed, and more that cannot be read are NOT listed",
        #list
      )
    )
    mark(
      "    !! (see Problems; numbers count only the listed rules). Read its file: "
        .. u(a.file or "?")
    )
  else
    add(
      string.format(
        "    its own permission rules (%d, all listed; numbered in its order, the last rule that matches decides):",
        #list
      )
    )
  end
  local function rule(e)
    return M.line(e.rule, string.format("       #%d ", e.n))
  end
  if #allow > 0 then
    mark(
      string.format(
        "    !! ALLOW WITHOUT ASKING (%d): this agent may do these without asking you",
        #allow
      )
    )
    for _, e in ipairs(allow) do
      mark(rule(e))
    end
  end
  if #unknown > 0 then
    mark(
      string.format(
        "    !! effect this editor does not know (%d): these may let this agent act without asking",
        #unknown
      )
    )
    for _, e in ipairs(unknown) do
      mark(rule(e))
    end
  end
  if #other > 0 then
    add(string.format("    ask first or deny (%d):", #other))
    for _, e in ipairs(other) do
      add(rule(e))
    end
  end
  if partial then
    mark(
      string.format(
        "    !! (end of the %d listed rules of agent `%s`: rules that cannot be read are left out; read its file)",
        #list,
        u(a.id or "?")
      )
    )
  elseif #list > M.LONG then
    add(
      string.format(
        "    (end of the %d rules of agent `%s`: none is left out; the window scrolls)",
        #list,
        u(a.id or "?")
      )
    )
  end
end

return M
