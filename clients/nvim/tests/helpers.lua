-- A small test harness for headless Neovim. No dependencies.
--
--   local t = require("helpers")
--   t.test("name", function() t.eq(1 + 1, 2) end)
--
-- tests/run.lua loads every *_spec.lua file and runs the tests in order.

local M = {}

M.tests = {}
M.current_file = nil

local tests_dir = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h")
M.tests_dir = tests_dir
M.plugin_dir = vim.fn.fnamemodify(tests_dir, ":h")
M.repo_root = vim.fn.fnamemodify(M.plugin_dir, ":h:h")
M.fixtures_dir = vim.env.AC_FIXTURES_DIR or (M.repo_root .. "/fixtures")

--- The fixture replayer binary (crates/ac-fixtures).
function M.replayer()
  if vim.env.AC_FIXTURES_REPLAY and vim.env.AC_FIXTURES_REPLAY ~= "" then
    return vim.env.AC_FIXTURES_REPLAY
  end
  local target = vim.env.CARGO_TARGET_DIR
  if not target or target == "" then
    target = M.repo_root .. "/target"
  end
  return target .. "/debug/ac-fixtures-replay"
end

---@param name string
---@param fn fun()
function M.test(name, fn)
  M.tests[#M.tests + 1] = { name = name, fn = fn, file = M.current_file }
end

-- ---------------------------------------------------------------------------
-- Assertions

local function is_empty_table(v)
  return type(v) == "table" and next(v) == nil
end

--- Structural difference between two values, or nil when they are equal.
--- Tables compare by content (metatables ignored, so `{}` and
--- `vim.empty_dict()` are equal); nil and an absent key are the same.
---@return string|nil
function M.diff(actual, expected, path)
  path = path or "$"
  if type(actual) ~= type(expected) then
    if
      (is_empty_table(actual) and expected == nil) or (is_empty_table(expected) and actual == nil)
    then
      return nil
    end
    return string.format(
      "%s: expected %s, got %s",
      path,
      vim.inspect(expected, { depth = 2 }),
      vim.inspect(actual, { depth = 2 })
    )
  end
  if type(actual) ~= "table" then
    if actual ~= expected then
      return string.format(
        "%s: expected %s, got %s",
        path,
        vim.inspect(expected),
        vim.inspect(actual)
      )
    end
    return nil
  end
  local keys = {}
  for k in pairs(actual) do
    keys[k] = true
  end
  for k in pairs(expected) do
    keys[k] = true
  end
  local sorted = vim.tbl_keys(keys)
  table.sort(sorted, function(a, b)
    return tostring(a) < tostring(b)
  end)
  for _, k in ipairs(sorted) do
    local d = M.diff(actual[k], expected[k], path .. "." .. tostring(k))
    if d then
      return d
    end
  end
  return nil
end

function M.eq(actual, expected, msg)
  local d = M.diff(actual, expected)
  if d then
    error((msg and (msg .. ": ") or "") .. d, 2)
  end
end

function M.ok(value, msg)
  if not value then
    error(msg or "expected a true value", 2)
  end
end

function M.contains(haystack, needle, msg)
  if type(haystack) == "table" then
    haystack = table.concat(haystack, "\n")
  end
  if not tostring(haystack):find(needle, 1, true) then
    error(
      string.format("%sexpected to find %q in:\n%s", msg and (msg .. ": ") or "", needle, haystack),
      2
    )
  end
end

--- Runs the event loop until `cond()` is true; fails after `timeout` ms.
function M.wait_for(cond, msg, timeout)
  local ok = vim.wait(timeout or 5000, cond, 5)
  if not ok then
    error("timed out waiting for " .. (msg or "a condition"), 2)
  end
end

--- Runs the event loop for `ms` milliseconds.
function M.sleep(ms)
  vim.wait(ms, function()
    return false
  end, 5)
end

-- ---------------------------------------------------------------------------
-- Fixtures

local json = require("agentcode.json")

function M.read_json(path)
  local f = assert(io.open(path, "r"), "cannot open " .. path)
  local text = f:read("*a")
  f:close()
  return assert(json.decode(text))
end

function M.load_transcript(name)
  local records = {}
  for line in io.lines(M.fixtures_dir .. "/" .. name .. ".jsonl") do
    if line ~= "" then
      records[#records + 1] = assert(json.decode(line))
    end
  end
  return records
end

function M.scenarios()
  return M.read_json(M.fixtures_dir .. "/index.json").scenarios
end

--- Writes a transcript (a list of records) to a temporary file and returns
--- its path, for the replayer.
function M.write_transcript(records)
  local path = vim.fn.tempname() .. ".jsonl"
  local f = assert(io.open(path, "w"))
  for _, r in ipairs(records) do
    f:write(json.encode(r), "\n")
  end
  f:close()
  return path
end

--- A copy of a scenario's transcript with a `project/list` exchange inserted
--- before the first `session/create` of client `a`, answering with the
--- fixture project rooted at `root`, so the plugin's own "new session" flow
--- (which looks the project up first) can be replayed.
function M.with_project_list(name, root, opts)
  opts = opts or {}
  local records = M.load_transcript(name)
  local out = {}
  local done = false
  local project = {
    id = "prj_0001",
    name = "project",
    root = root,
    git = false,
    created_at = "2026-01-01T00:00:00.000Z",
  }
  local function exchange(r, id, method, params, result)
    out[#out + 1] = {
      type = "message",
      client = "a",
      conn = r.conn,
      dir = "to_server",
      t = r.t,
      message = { jsonrpc = "2.0", id = id, method = method, params = params },
    }
    out[#out + 1] = {
      type = "message",
      client = "a",
      conn = r.conn,
      dir = "to_client",
      t = r.t,
      message = { jsonrpc = "2.0", id = id, result = result },
    }
  end
  for _, r in ipairs(records) do
    if
      not done
      and r.type == "message"
      and r.client == "a"
      and r.dir == "to_server"
      and r.message.method == "session/create"
    then
      done = true
      if opts.add then
        exchange(r, 9000, "project/list", json.object(), { projects = {} })
        exchange(r, 9001, "project/add", { root = root }, { project = project })
      else
        exchange(r, 9000, "project/list", json.object(), { projects = { project } })
      end
    end
    out[#out + 1] = r
  end
  return out
end

--- A transcript made of a scenario's header and the records of one
--- connection of client `a`, so a freshly started replayer plays that
--- connection from its `initialize` on.
function M.connection_slice(name, conn)
  local out = {}
  for _, r in ipairs(M.load_transcript(name)) do
    if r.type == "header" then
      out[#out + 1] = r
    elseif r.client == "a" and r.conn == conn and r.type == "message" then
      out[#out + 1] = r
    end
  end
  return out
end

--- The bridge command: the replayer playing a scenario name or a transcript
--- file, with extra arguments.
function M.replay_cmd(target, ...)
  local cmd = { M.replayer(), target, "--fixtures", M.fixtures_dir }
  vim.list_extend(cmd, { ... })
  return cmd
end

--- The expected final view of client `a` in a scenario.
function M.final_view(name, client)
  local views = M.read_json(M.fixtures_dir .. "/" .. name .. ".view.json")
  for _, v in ipairs(views.views) do
    if v.client == (client or "a") then
      return v.final, v
    end
  end
  error("no view for " .. name)
end

-- ---------------------------------------------------------------------------
-- Notifications

M.notifications = {}
local real_notify = vim.notify

--- Captures vim.notify calls in M.notifications until the test ends.
function M.capture_notify()
  M.notifications = {}
  vim.notify = function(msg, level)
    table.insert(M.notifications, { msg = msg, level = level })
  end
  return M.notifications
end

--- The captured notifications whose text contains `needle`.
function M.notified(needle)
  local out = {}
  for _, n in ipairs(M.notifications) do
    if tostring(n.msg):find(needle, 1, true) then
      out[#out + 1] = n
    end
  end
  return out
end

-- ---------------------------------------------------------------------------
-- Running

M.before_each = {}
M.after_each = {
  function()
    vim.notify = real_notify
  end,
}

function M.run(filter)
  local passed, failed = 0, {}
  for _, test in ipairs(M.tests) do
    if not filter or test.name:find(filter, 1, true) or (test.file or ""):find(filter, 1, true) then
      for _, f in ipairs(M.before_each) do
        f()
      end
      local ok, err = xpcall(test.fn, debug.traceback)
      for _, f in ipairs(M.after_each) do
        local ok2, err2 = pcall(f)
        if ok and not ok2 then
          ok, err = false, "cleanup: " .. tostring(err2)
        end
      end
      if ok then
        passed = passed + 1
        io.stdout:write("ok   ", test.name, "\n")
      else
        failed[#failed + 1] = { name = test.name, err = err }
        io.stdout:write("FAIL ", test.name, "\n")
      end
    end
  end
  for _, f in ipairs(failed) do
    io.stdout:write("\n--- ", f.name, "\n", tostring(f.err), "\n")
  end
  io.stdout:write(string.format("\n%d passed, %d failed\n", passed, #failed))
  return #failed
end

return M
