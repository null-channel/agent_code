// How each project's folder in the sidebar is drawn in this browser: collapsed or not, and
// whether all its sessions are shown. Only how one browser looks (the order and the archive
// are the server's), so it is kept in `localStorage`, per server and project:
//
//   agentcode.web.sidebar.folds.v1 = { "<server id>": { "<project id>": { "c": 1, "a": 1, "t": <ms> } } }
//
// `c` collapsed, `a` all sessions shown, `t` when it was last changed. Only folders that
// differ from the default are kept, and at most `MAX_ENTRIES` of them (the oldest go first),
// so it cannot grow without bound. Whatever else is found there is ignored. Every sidebar
// on the page (the column and the phone drawer) and other tabs see each change.

import { useCallback, useSyncExternalStore } from "react";

export const FOLDS_KEY = "agentcode.web.sidebar.folds.v1";
/** The most folders kept, across all servers. */
export const MAX_ENTRIES = 300;

interface Fold {
  readonly c?: 1;
  readonly a?: 1;
  readonly t: number;
}

type Folds = Readonly<Record<string, Readonly<Record<string, Fold>>>>;

const EMPTY: Folds = {};

function isRecord(v: unknown): v is Record<string, unknown> {
  return v !== null && typeof v === "object" && !Array.isArray(v);
}

/** What storage holds, with everything that is not a well-formed folder left out. */
export function parseFolds(text: string | null): Folds {
  if (text === null) return EMPTY;
  let raw: unknown;
  try {
    raw = JSON.parse(text);
  } catch {
    return EMPTY;
  }
  if (!isRecord(raw)) return EMPTY;
  const out: Record<string, Record<string, Fold>> = {};
  for (const [server, projects] of Object.entries(raw)) {
    if (!isRecord(projects)) continue;
    const kept: Record<string, Fold> = {};
    for (const [project, fold] of Object.entries(projects)) {
      if (!isRecord(fold)) continue;
      const c = fold.c === 1;
      const a = fold.a === 1;
      if (!c && !a) continue;
      const t = typeof fold.t === "number" && Number.isFinite(fold.t) ? fold.t : 0;
      kept[project] = { ...(c ? { c: 1 } : {}), ...(a ? { a: 1 } : {}), t };
    }
    if (Object.keys(kept).length > 0) out[server] = kept;
  }
  return out;
}

/** `folds` with at most `max` folders: the most recently changed. */
export function boundFolds(folds: Folds, max = MAX_ENTRIES): Folds {
  const all: [string, string, Fold][] = [];
  for (const [server, projects] of Object.entries(folds)) {
    for (const [project, fold] of Object.entries(projects)) all.push([server, project, fold]);
  }
  if (all.length <= max) return folds;
  all.sort((x, y) => y[2].t - x[2].t);
  const out: Record<string, Record<string, Fold>> = {};
  for (const [server, project, fold] of all.slice(0, max)) {
    const projects = out[server] ?? {};
    projects[project] = fold;
    out[server] = projects;
  }
  return out;
}

let cache: { text: string | null; folds: Folds } | null = null;
const listeners = new Set<() => void>();

function read(): string | null {
  try {
    return window.localStorage.getItem(FOLDS_KEY);
  } catch {
    return null;
  }
}

function snapshot(): Folds {
  // Read again each time: another tab, or a test, may have changed it. Parsed only when the
  // text changed, so the snapshot keeps its identity.
  const text = read();
  if (cache === null || cache.text !== text) cache = { text, folds: parseFolds(text) };
  return cache.folds;
}

function emit(): void {
  for (const l of listeners) l();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  const onStorage = (e: StorageEvent) => {
    if (e.key === null || e.key === FOLDS_KEY) listener();
  };
  window.addEventListener("storage", onStorage);
  return () => {
    listeners.delete(listener);
    window.removeEventListener("storage", onStorage);
  };
}

/** Changes one folder, starting from what storage holds now. */
function change(server: string, project: string, patch: { c?: boolean; a?: boolean }): void {
  const folds = snapshot();
  const held = folds[server]?.[project];
  const c = patch.c ?? held?.c === 1;
  const a = patch.a ?? held?.a === 1;
  const projects: Record<string, Fold> = { ...(folds[server] ?? {}) };
  if (c || a) {
    projects[project] = { ...(c ? { c: 1 } : {}), ...(a ? { a: 1 } : {}), t: Date.now() };
  } else {
    delete projects[project];
  }
  const next: Record<string, Readonly<Record<string, Fold>>> = { ...folds, [server]: projects };
  if (Object.keys(projects).length === 0) delete next[server];
  const text = JSON.stringify(boundFolds(next));
  try {
    window.localStorage.setItem(FOLDS_KEY, text);
    cache = null;
  } catch {
    // Not kept (storage full or refused): it still holds on this page.
    cache = { text: read(), folds: boundFolds(next) };
  }
  emit();
}

export interface FoldState {
  readonly collapsed: boolean;
  readonly showAll: boolean;
  readonly setCollapsed: (collapsed: boolean) => void;
  readonly setShowAll: (showAll: boolean) => void;
}

/** One project's folder on one server. `server` is null until connected: nothing is kept then. */
export function useFold(server: string | null, project: string): FoldState {
  const folds = useSyncExternalStore(subscribe, snapshot, snapshot);
  const fold = server === null ? undefined : folds[server]?.[project];
  const setCollapsed = useCallback(
    (v: boolean) => {
      if (server !== null) change(server, project, { c: v });
    },
    [server, project],
  );
  const setShowAll = useCallback(
    (v: boolean) => {
      if (server !== null) change(server, project, { a: v });
    },
    [server, project],
  );
  return { collapsed: fold?.c === 1, showAll: fold?.a === 1, setCollapsed, setShowAll };
}
