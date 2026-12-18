// Delegations live in ordinary session history. Index the items of a held
// turn once so streaming another turn doesn't rescan its entire transcript.
import type { AnyItem, Item, Turn } from "@agentcode/protocol";
import { isKnownItem } from "@agentcode/protocol";
import type { SessionView } from "./session-view.js";
import { withSubagentActivity } from "./subagent-activity.js";

type Call = Extract<Item, { kind: "tool_call" }>;

export interface SubagentRun {
  readonly item: Call;
  /** Missing if the item's turn is outside the loaded window. */
  readonly turn: Turn | undefined;
  /** Nearest enclosing subagent, including through intermediate tools. */
  readonly parent: Call | undefined;
  /** All nested items in session order, including further delegations. */
  readonly steps: readonly AnyItem[];
  /** At least one open request about this task or one of its steps. */
  readonly needsAnswer: boolean;
}

type Indexed = Pick<SubagentRun, "item" | "parent" | "steps">;
const indexed = new WeakMap<readonly AnyItem[], Indexed[]>();

function index(items: readonly AnyItem[]): Indexed[] {
  const cached = indexed.get(items);
  if (cached) return cached;
  const runs = new Map<string, { item: Call; parent: Call | undefined; steps: AnyItem[] }>();
  for (const item of items) {
    if (isKnownItem(item) && item.kind === "tool_call" && item.tool.kind === "subagent") {
      runs.set(item.id, { item, parent: undefined, steps: [] });
    }
  }
  if (runs.size > 0) {
    const parents = new Map(items.map((i) => [i.id, i.parent_id]));
    for (const item of items) {
      if (!item.parent_id) continue;
      const seen = new Set([item.id]);
      const task = runs.get(item.id);
      let id: AnyItem["parent_id"] = item.parent_id;
      while (id && !seen.has(id)) {
        seen.add(id);
        const run = runs.get(id);
        if (run) {
          run.steps.push(item);
          if (task && !task.parent) task.parent = run.item;
        }
        id = parents.get(id);
      }
    }
  }
  const result = [...runs.values()];
  indexed.set(items, result);
  return result;
}

const cache = new WeakMap<SessionView, readonly SubagentRun[]>();

/** One entry per invocation, independent of driver, tool name or capability changes.
 * Rewound turns are excluded. Loading older history fills missing ancestors. */
export function subagentRuns(view: SessionView): readonly SubagentRun[] {
  const cached = cache.get(view);
  if (cached) return cached;
  const open = new Set(view.openRequests.map((r) => r.item_id));
  const result: SubagentRun[] = [];
  function add(items: readonly AnyItem[], turn?: Turn) {
    for (const run of index(withSubagentActivity(items, turn))) {
      const needsAnswer =
        open.size > 0 && (open.has(run.item.id) || run.steps.some((i) => open.has(i.id)));
      result.push({ ...run, turn, needsAnswer });
    }
  }
  for (const group of view.orphans) add(group.items);
  for (const { turn, items } of view.turns) {
    if (!turn.rewound_at) add(items, turn);
  }
  cache.set(view, result);
  return result;
}
