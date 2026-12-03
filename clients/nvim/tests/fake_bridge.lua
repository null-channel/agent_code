-- A scripted stand-in for the bridge, for cases the recorded transcripts do
-- not hold (a reconnect at an exact moment). Run as
--   nvim --headless -u NONE -l tests/fake_bridge.lua <scenario>
-- It reads JSON-RPC lines on stdin and answers per scenario.
--
--   retry             turn/start #1 is cut by a reconnect (-32000 between
--                     `disconnected` and `connected`); #2 is answered with
--                     the key it carried and its count.
--   lost_subscribe    session/subscribe #1 is never answered; the bridge
--                     reconnects; #2 gets a snapshot.
--   late_error        session/subscribe #1 gets -32000 only after the
--                     bridge reported `connected` again; #2 gets a snapshot.

local scenario = arg[1]
local counts = {}

local function send(msg)
  io.stdout:write(vim.json.encode(msg), "\n")
  io.stdout:flush()
end

local function status(state)
  send({ jsonrpc = "2.0", method = "bridge/status", params = { state = state } })
end

local function snapshot(sid)
  return {
    mode = "snapshot",
    session = {
      id = sid,
      project_id = "prj_1",
      agent_id = "mock",
      status = "idle",
      usage = vim.empty_dict(),
      capabilities = vim.empty_dict(),
      config = vim.empty_dict(),
      workspace = { mode = "in_place", path = "/tmp" },
      created_at = "2026-01-01T00:00:00.000Z",
      updated_at = "2026-01-01T00:00:00.000Z",
      last_seq = 3,
    },
    turns = {},
    items = {},
    requests = {},
    in_flight = {},
    last_seq = 3,
    has_older = false,
  }
end

local NOT_CONNECTED = { code = -32000, message = "the bridge is not connected to the server" }

for line in io.lines() do
  local ok, msg = pcall(vim.json.decode, line)
  if ok and type(msg) == "table" and msg.method then
    local m = msg.method
    counts[m] = (counts[m] or 0) + 1
    local n = counts[m]
    if m == "initialize" then
      send({
        jsonrpc = "2.0",
        id = msg.id,
        result = { protocol = 1, scopes = { "admin" }, server = { name = "fake" } },
      })
    elseif scenario == "retry" and m == "turn/start" then
      if n == 1 then
        status("disconnected")
        send({ jsonrpc = "2.0", id = msg.id, error = NOT_CONNECTED })
        status("connected")
      else
        send({
          jsonrpc = "2.0",
          id = msg.id,
          result = { key = msg.params.idempotency_key, n = n },
        })
      end
    elseif m == "session/subscribe" then
      if n == 1 and scenario == "lost_subscribe" then
        status("disconnected")
        status("connected")
      elseif n == 1 and scenario == "late_error" then
        status("disconnected")
        status("connected")
        send({ jsonrpc = "2.0", id = msg.id, error = NOT_CONNECTED })
      else
        send({ jsonrpc = "2.0", id = msg.id, result = snapshot(msg.params.session_id) })
      end
    elseif msg.id ~= nil then
      send({ jsonrpc = "2.0", id = msg.id, result = vim.empty_dict() })
    end
  end
end
