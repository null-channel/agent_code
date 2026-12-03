-- The permission rules a project's configuration file sets
-- (`permission_rules` of `project/config`), for the trust preview.
--
-- An `allow` rule lets an agent act without asking, so allow rules come
-- first, under a heading that says so, marked like problems. A rule with
-- an effect this plugin does not know (from a newer server) comes next,
-- marked too, never counted as ask or deny. Ask and deny rules follow. Each rule is one line: its effect, its action and its
-- resource, the resource last and in backquotes, so nothing after it on
-- the line can be faked. Every value goes through agentcode.text.one_line
-- (trust.preview.value): a newline, an escape sequence or an invisible
-- character in a glob shows as a symbol, never as a line of its own.

local preview = require("agentcode.trust.preview")

local M = {}

--- The rules of `cfg`, split into allow rules, ask and deny rules, and
--- rules with an effect this plugin does not know, each in file order. An
--- unknown effect is taken for neither: it is shown on its own, marked,
--- because it may widen what an agent does as much as an allow.
---@param cfg table a ProjectConfigResult
---@return table[] allow, table[] other, table[] unknown
function M.split(cfg)
  local allow, other, unknown = {}, {}, {}
  for _, r in ipairs((cfg or {}).permission_rules or {}) do
    if type(r) == "table" then
      if r.effect == "allow" then
        allow[#allow + 1] = r
      elseif r.effect == "ask" or r.effect == "deny" then
        other[#other + 1] = r
      else
        unknown[#unknown + 1] = r
      end
    end
  end
  return allow, other, unknown
end

--- The number of allow rules in `cfg`.
---@param cfg table
---@return integer
function M.allow_count(cfg)
  local allow = M.split(cfg)
  return #allow
end

--- One rule's line: effect, action, then the resource exactly.
---@param r table a ProjectConfigRule
---@return string
function M.line(r)
  local u = preview.value
  return "   "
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

--- Appends the rules section through `add(line)` and `mark(line)` (a line
--- shown like a problem).
---@param cfg table a ProjectConfigResult
---@param add fun(line: string)
---@param mark fun(line: string)
function M.render(cfg, add, mark)
  local allow, other, unknown = M.split(cfg)
  add("")
  if #allow == 0 and #other == 0 and #unknown == 0 then
    add("## Permission rules (0)")
    add("  none")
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

return M
