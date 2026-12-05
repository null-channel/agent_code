// The model and effort last chosen for a new session of each agent (picked, or remembered
// and used again; not the agent's defaults), so the next new session of that agent starts on
// them. Kept in this browser's `localStorage`:
//
//   agentcode.web.start-config.v1 = { "<agent id>": { "model": "...", "effort": "...", "t": <ms> } }
//
// At most `MAX_AGENTS` agents are kept (the oldest go first). Anything malformed is ignored,
// and storage that is missing or refuses leaves nothing remembered; nothing here throws.

import type { StartChoice } from "./start-config";

export const START_CONFIG_KEY = "agentcode.web.start-config.v1";
/** The most agents remembered. */
export const MAX_AGENTS = 50;

interface Entry extends StartChoice {
  readonly t: number;
}

function isRecord(v: unknown): v is Record<string, unknown> {
  return v !== null && typeof v === "object" && !Array.isArray(v);
}

/** What storage holds, by agent id, with everything not well-formed left out. */
export function parseStartMemory(text: string | null): Map<string, Entry> {
  const out = new Map<string, Entry>();
  if (text === null) return out;
  let raw: unknown;
  try {
    raw = JSON.parse(text);
  } catch {
    return out;
  }
  if (!isRecord(raw)) return out;
  for (const [agent, entry] of Object.entries(raw)) {
    if (!isRecord(entry)) continue;
    const model = typeof entry.model === "string" && entry.model !== "" ? entry.model : undefined;
    const effort =
      typeof entry.effort === "string" && entry.effort !== "" ? entry.effort : undefined;
    if (model === undefined && effort === undefined) continue;
    const t = typeof entry.t === "number" && Number.isFinite(entry.t) ? entry.t : 0;
    out.set(agent, {
      ...(model !== undefined ? { model } : {}),
      ...(effort !== undefined ? { effort } : {}),
      t,
    });
  }
  return out;
}

/** The stored text for `memory`, keeping the `max` most recently changed agents. */
export function serializeStartMemory(memory: Map<string, Entry>, max = MAX_AGENTS): string {
  const kept = [...memory.entries()].sort((x, y) => y[1].t - x[1].t).slice(0, max);
  // Built without a prototype: an agent id such as `__proto__` is an ordinary key here.
  const out: Record<string, Entry> = Object.create(null);
  for (const [agent, entry] of kept) out[agent] = entry;
  return JSON.stringify(out);
}

function read(): string | null {
  try {
    return window.localStorage.getItem(START_CONFIG_KEY);
  } catch {
    return null;
  }
}

/** What is remembered for `agent`, or undefined. */
export function rememberedStart(agent: string): StartChoice | undefined {
  const entry = parseStartMemory(read()).get(agent);
  if (entry === undefined) return undefined;
  return {
    ...(entry.model !== undefined ? { model: entry.model } : {}),
    ...(entry.effort !== undefined ? { effort: entry.effort } : {}),
  };
}

/** Remembers what was chosen for `agent`; nothing chosen forgets it. */
export function rememberStart(agent: string, sent: StartChoice | undefined): void {
  const memory = parseStartMemory(read());
  if (sent?.model === undefined && sent?.effort === undefined) {
    if (!memory.delete(agent)) return;
  } else {
    memory.set(agent, {
      ...(sent.model !== undefined ? { model: sent.model } : {}),
      ...(sent.effort !== undefined ? { effort: sent.effort } : {}),
      t: Date.now(),
    });
  }
  try {
    window.localStorage.setItem(START_CONFIG_KEY, serializeStartMemory(memory));
  } catch {
    // Not kept (storage full or refused): the session was started all the same.
  }
}
