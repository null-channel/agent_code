-- Projects: the server-side root a session works in. A new session is created
-- for the project of the current working directory, adding the project on
-- the server first when it is not known.

local client = require("agentcode.client")

local M = {}

-- Project ids by normalized root, for this connection's server.
M.cache = {}

---@param path string
---@return string
local function norm(path)
  local abs = vim.fn.fnamemodify(path, ":p")
  local real = (vim.uv or vim.loop).fs_realpath(abs) or abs
  real = vim.fs.normalize(real)
  if #real > 1 and real:sub(-1) == "/" then
    real = real:sub(1, -2)
  end
  return real
end
M.normalize = norm

--- The project among `projects` whose root is `dir` or the closest parent of
--- it.
---@param projects table[]
---@param dir string normalized
---@return table|nil
function M.find(projects, dir)
  local best, best_len = nil, -1
  for _, p in ipairs(projects or {}) do
    if type(p.root) == "string" then
      local root = vim.fs.normalize(p.root)
      if #root > 1 and root:sub(-1) == "/" then
        root = root:sub(1, -2)
      end
      local inside = dir == root or dir:sub(1, #root + 1) == root .. "/" or root == "/"
      if inside and #root > best_len then
        best, best_len = p, #root
      end
    end
  end
  return best
end

--- Calls `cb(err, project)` with the project for `dir` (default: the current
--- working directory), adding it when the server does not know it.
---@param dir string|nil
---@param cb fun(err: table|nil, project: table|nil)
function M.ensure(dir, cb)
  dir = norm(dir or vim.fn.getcwd())
  local cached = M.cache[dir]
  if cached then
    cb(nil, cached)
    return
  end
  M.lookup(dir, function(err, found)
    if err or found then
      cb(err, found)
      return
    end
    client.call("project/add", { root = dir }, function(aerr, added)
      if aerr then
        cb(aerr, nil)
        return
      end
      local project = added and added.project
      M.cache[dir] = project
      if project then
        require("agentcode.trust").remember({ project })
      end
      cb(nil, project)
    end)
  end)
end

--- Calls `cb(err, project)` with the project for `dir` (default: the
--- current working directory), or `cb(nil, nil)` when the server knows
--- none. Never adds one.
---@param dir string|nil
---@param cb fun(err: table|nil, project: table|nil)
function M.lookup(dir, cb)
  dir = norm(dir or vim.fn.getcwd())
  local cached = M.cache[dir]
  if cached then
    cb(nil, cached)
    return
  end
  client.call("project/list", nil, function(err, result)
    if err then
      cb(err, nil)
      return
    end
    local list = (result and result.projects) or {}
    require("agentcode.trust").remember(list)
    local found = M.find(list, dir)
    if found then
      M.cache[dir] = found
    end
    cb(nil, found)
  end)
end

return M
