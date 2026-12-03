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

--- An empty table that encodes as a JSON object.
---@return table
function M.object()
  return vim.empty_dict()
end

return M
