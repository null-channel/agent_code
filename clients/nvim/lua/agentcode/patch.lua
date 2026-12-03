-- Unified diffs as `workspace/diff` returns them: hunk headers, the first
-- changed line, and undoing a diff (from the newer text back to the older),
-- which gives the file as it was at a checkpoint the server only names as
-- the older side of a diff. Pure functions, no editor state.

local M = {}

---@class agentcode.Hunk
---@field old_start integer
---@field old_count integer
---@field new_start integer
---@field new_count integer
---@field old string[] the older side's lines (context and removed)
---@field new string[] the newer side's lines (context and added)

--- Splits text into lines; a final newline does not add an empty line.
---@param text string|nil
---@return string[]
function M.lines(text)
  if text == nil or text == "" then
    return {}
  end
  local out = vim.split(text, "\n", { plain = true })
  if out[#out] == "" then
    out[#out] = nil
  end
  return out
end

local function no_cr(line)
  if line:sub(-1) == "\r" then
    return line:sub(1, -2)
  end
  return line
end

--- The lines of a file with CRLF line ends without their CRs, as a buffer
--- in 'fileformat' dos holds them. Like Neovim's own detection, a file is
--- CRLF only when every line ends in CR; otherwise the lines come back as
--- they are.
---@param lines string[]
---@return string[]
function M.strip_cr(lines)
  if #lines == 0 then
    return lines
  end
  for _, l in ipairs(lines) do
    if l:sub(-1) ~= "\r" then
      return lines
    end
  end
  local out = {}
  for i, l in ipairs(lines) do
    out[i] = no_cr(l)
  end
  return out
end

--- The hunks of a unified diff for one file.
---@param unified string|nil
---@return agentcode.Hunk[]
function M.hunks(unified)
  local hunks = {}
  local cur
  for _, line in ipairs(M.lines(unified)) do
    local os_, oc, ns, nc = line:match("^@@ %-(%d+),?(%d*) %+(%d+),?(%d*) @@")
    if os_ then
      cur = {
        old_start = tonumber(os_),
        old_count = oc == "" and 1 or tonumber(oc),
        new_start = tonumber(ns),
        new_count = nc == "" and 1 or tonumber(nc),
        old = {},
        new = {},
      }
      hunks[#hunks + 1] = cur
    elseif cur then
      local mark, rest = line:sub(1, 1), line:sub(2)
      if mark == " " then
        cur.old[#cur.old + 1] = rest
        cur.new[#cur.new + 1] = rest
      elseif mark == "-" then
        cur.old[#cur.old + 1] = rest
      elseif mark == "+" then
        cur.new[#cur.new + 1] = rest
      elseif line == "" then
        -- Some writers drop the space of an empty context line.
        cur.old[#cur.old + 1] = ""
        cur.new[#cur.new + 1] = ""
      end
      -- "\ No newline at end of file" and anything else: ignored.
    end
  end
  return hunks
end

--- The first line of the newer side that a diff changes (1-based), for a
--- quickfix entry; 1 when there is none.
---@param unified string|nil
---@return integer
function M.first_line(unified)
  local h = M.hunks(unified)[1]
  if not h then
    return 1
  end
  -- Skip the leading context.
  local i = 1
  while h.old[i] ~= nil and h.old[i] == h.new[i] do
    i = i + 1
  end
  return math.max(1, h.new_start + i - 1)
end

--- The older text, given the newer text and the diff between them. Fails
--- with a message when the diff does not fit the newer text.
---@param new_lines string[]
---@param unified string|nil
---@return string[]|nil lines, string|nil err
function M.reverse(new_lines, unified)
  local out = {}
  local pos = 1 -- next line of new_lines to copy
  -- A file with CRLF line ends: the diff's lines end in CR, while the text
  -- read the way Neovim reads a file (readfile(), a buffer in 'fileformat'
  -- dos, strip_cr) has none. Lines then match without their CR, and the
  -- older side comes back without CRs too.
  local cr_free = true
  for _, l in ipairs(new_lines) do
    if l:sub(-1) == "\r" then
      cr_free = false
      break
    end
  end
  local function same(a, b)
    return a == b or (a ~= nil and b ~= nil and no_cr(a) == no_cr(b))
  end
  for _, h in ipairs(M.hunks(unified)) do
    -- A hunk with no lines on the newer side starts after line new_start.
    local start = h.new_count == 0 and h.new_start + 1 or h.new_start
    if start < pos then
      return nil, "overlapping hunks"
    end
    for i = pos, start - 1 do
      if new_lines[i] == nil then
        return nil, "the diff does not fit the file (line " .. i .. ")"
      end
      out[#out + 1] = new_lines[i]
    end
    for i, l in ipairs(h.new) do
      if not same(new_lines[start + i - 1], l) then
        return nil, "the diff does not fit the file (line " .. (start + i - 1) .. ")"
      end
    end
    for _, l in ipairs(h.old) do
      out[#out + 1] = cr_free and no_cr(l) or l
    end
    pos = start + #h.new
  end
  for i = pos, #new_lines do
    out[#out + 1] = new_lines[i]
  end
  return out, nil
end

return M
