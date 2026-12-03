-- JSON for the wire. Decoding turns every JSON null into nil (never vim.NIL),
-- so an absent field and an explicit null read the same, as the protocol
-- requires (docs/protocol.md section 5). An empty Lua table encodes as `[]`;
-- the server accepts that for params and objects, and `M.object()` gives a
-- real `{}` where it reads better.

local M = {}

local DECODE_OPTS = { luanil = { object = true, array = true } }

--- Decodes one JSON text. Returns nil and an error message on bad input.
---@param text string
---@return any value, string|nil err
function M.decode(text)
  local ok, value = pcall(vim.json.decode, text, DECODE_OPTS)
  if not ok then
    return nil, tostring(value)
  end
  return value, nil
end

--- Encodes a value as one line of JSON (no embedded newlines).
---@param value any
---@return string
function M.encode(value)
  return vim.json.encode(value)
end

--- Indented JSON with sorted keys, as lines, for showing a document.
---@param value any
---@return string[]
function M.pretty(value)
  local out = {}
  local function emit(v, indent, prefix, suffix)
    local pad = string.rep("  ", indent)
    if type(v) ~= "table" or next(v) == nil then
      local text
      if type(v) == "table" then
        text = getmetatable(v) == getmetatable(vim.empty_dict()) and "{}" or "[]"
      else
        text = vim.json.encode(v)
      end
      out[#out + 1] = pad .. prefix .. text .. suffix
      return
    end
    if vim.islist(v) then
      out[#out + 1] = pad .. prefix .. "["
      for i, x in ipairs(v) do
        emit(x, indent + 1, "", i < #v and "," or "")
      end
      out[#out + 1] = pad .. "]" .. suffix
      return
    end
    local keys = vim.tbl_keys(v)
    table.sort(keys, function(a, b)
      return tostring(a) < tostring(b)
    end)
    out[#out + 1] = pad .. prefix .. "{"
    for i, k in ipairs(keys) do
      emit(v[k], indent + 1, vim.json.encode(tostring(k)) .. ": ", i < #keys and "," or "")
    end
    out[#out + 1] = pad .. "}" .. suffix
  end
  emit(value, 0, "", "")
  return out
end

--- An empty table that encodes as a JSON object.
---@return table
function M.object()
  return vim.empty_dict()
end

return M
