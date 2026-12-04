-- Usage formatting against crates/ac-usage/format-vectors.json, and the
-- harness's own comparison.

local t = require("helpers")
local format = require("agentcode.format")

local vectors = t.read_json(t.repo_root .. "/crates/ac-usage/format-vectors.json")

t.test("harness: diff finds differences and ignores empty-table kinds", function()
  t.ok(t.diff({ a = 1 }, { a = 2 }) ~= nil)
  t.ok(t.diff({ a = { b = { 1, 2 } } }, { a = { b = { 1 } } }) ~= nil)
  t.ok(t.diff({ a = vim.empty_dict() }, { a = {} }) == nil)
  t.ok(t.diff({ a = nil }, { a = {} }) == nil)
  t.ok(t.diff({ a = 1 }, {}) ~= nil)
end)

t.test("format: dash and labels", function()
  t.eq(format.DASH, vectors.dash)
  t.eq(format.LABELS, vectors.labels)
  t.eq(format.COST_LABELS, vectors.cost_labels)
end)

for _, name in ipairs({ "count", "compact", "money", "duration" }) do
  t.test("format: " .. name, function()
    for _, case in ipairs(vectors[name]) do
      t.eq(format[name](case["in"]), case.out, name .. "(" .. tostring(case["in"]) .. ")")
    end
  end)
end

t.test("format: percent", function()
  for _, case in ipairs(vectors.percent) do
    t.eq(format.percent(case["in"].used, case["in"].size), case.out, vim.inspect(case["in"]))
  end
end)

t.test("format: cost", function()
  for _, case in ipairs(vectors.cost) do
    t.eq(format.cost(case["in"].cost, case["in"].billing), case.out, case.name)
  end
end)

t.test("format: usage", function()
  for _, case in ipairs(vectors.usage) do
    t.eq(format.usage(case["in"].usage, case["in"].turns), case.out, case.name)
  end
end)

t.test("usage window: a row that is not a turn says what it is", function()
  local usage = require("agentcode.ui.usage")
  t.eq(usage.model_cell({ model = "gpt-x", purpose = "turn" }), "gpt-x")
  t.eq(usage.model_cell({ model = "gpt-x" }), "gpt-x")
  t.eq(usage.model_cell({ model = "gpt-mini", purpose = "title" }), "gpt-mini (session title)")
  t.eq(usage.model_cell({ model = "gpt-x", purpose = "compaction" }), "gpt-x (compaction)")
  -- A purpose this client does not know is shown as it is.
  t.eq(usage.model_cell({ purpose = "review" }), format.DASH .. " (review)")
end)
