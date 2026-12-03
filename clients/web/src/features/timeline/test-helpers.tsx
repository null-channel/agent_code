// Test helpers for the timeline: mount it on a session store, play a recorded scenario's
// messages into the store, answer calls from the recording, and give jsdom (which has no
// layout) the sizes the virtualised list needs.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
  type AgentClient,
  emptyView,
  SessionStore,
  type SessionView,
  ValueStore,
} from "@agentcode/client";
import type { AnyEvent, Session, SessionId } from "@agentcode/protocol";
import { act, render } from "@testing-library/react";
import { useSyncExternalStore } from "react";
import { vi } from "vitest";
import type { Call } from "../../extensions/types";
import {
  FIXTURES_DIR,
  loadTranscript,
  type MessageRecord,
  type Transcript,
} from "../../test/fixtures";
import { Timeline } from "./Timeline";

/** A store of views, a session store or a plain value store. */
export interface ViewSource {
  readonly getSnapshot: () => SessionView;
  readonly subscribe: (listener: () => void) => () => void;
}

/** Mounts the timeline on a view source, the way the session route does. */
export function Host({
  source,
  call,
  client,
}: {
  readonly source: ViewSource;
  readonly call: Call;
  readonly client: AgentClient;
}) {
  const view = useSyncExternalStore(source.subscribe, source.getSnapshot);
  if (view.session === null || view.capabilities === null) return null;
  return (
    <Timeline
      view={view}
      session={view.session}
      capabilities={view.capabilities}
      call={call}
      client={client}
      scopes={["read", "operate"]}
      serverCapabilities={{ workspace: { checkpoints: true, worktrees: false } }}
    />
  );
}

/** A call function that rejects everything (the default for tests that make no calls). */
export const noCall = ((method: string) =>
  Promise.reject(new Error(`unexpected call ${method}`))) as unknown as Call;

/** A client whose `loadOlder` is the given function. */
export function fakeClient(loadOlder: (id: SessionId) => Promise<boolean> = async () => false) {
  return { loadOlder: vi.fn(loadOlder) } as unknown as AgentClient & {
    loadOlder: ReturnType<typeof vi.fn>;
  };
}

export function mount(source: ViewSource, call: Call = noCall, client = fakeClient()) {
  return render(<Host source={source} call={call} client={client} />);
}

/** The scenarios in fixtures/index.json. */
export function scenarioNames(): string[] {
  const index = JSON.parse(readFileSync(join(FIXTURES_DIR, "index.json"), "utf8")) as {
    scenarios: { name: string }[];
  };
  return index.scenarios.map((s) => s.name);
}

/** One step of a recorded scenario for one client and session. */
export type Step =
  | { readonly kind: "subscribe"; readonly result: unknown }
  | { readonly kind: "event"; readonly event: AnyEvent }
  | { readonly kind: "page"; readonly result: unknown }
  | { readonly kind: "reply"; readonly method: string; readonly result: unknown };

/** The sessions a scenario's clients subscribe to, with the steps each receives. */
export function scenarioSessions(t: Transcript): Map<string, Step[]> {
  const out = new Map<string, Step[]>();
  const pending = new Map<string, { method: string; sessionId: string | undefined }>();
  const subscribed = new Map<string, string[]>();
  for (const r of t.records) {
    if (r.type !== "message") continue;
    const msg = r.message;
    if (r.dir === "to_server") {
      if (msg.id === undefined || typeof msg.method !== "string") continue;
      const params = msg.params as { session_id?: string } | undefined;
      pending.set(`${r.client}/${r.conn}/${JSON.stringify(msg.id)}`, {
        method: msg.method,
        sessionId: params?.session_id,
      });
      continue;
    }
    if (msg.method === "event") {
      const event = msg.params as AnyEvent & { session_id?: string };
      for (const s of subscribed.get(r.client) ?? []) {
        if (event.session_id === s) out.get(`${r.client}/${s}`)?.push({ kind: "event", event });
      }
      continue;
    }
    if (msg.id === undefined || !("result" in msg)) continue;
    const id = `${r.client}/${r.conn}/${JSON.stringify(msg.id)}`;
    const p = pending.get(id);
    pending.delete(id);
    if (p === undefined || p.sessionId === undefined) continue;
    const k = `${r.client}/${p.sessionId}`;
    if (p.method === "session/subscribe") {
      if (!out.has(k)) {
        out.set(k, []);
        subscribed.set(r.client, [...(subscribed.get(r.client) ?? []), p.sessionId]);
      }
      out.get(k)?.push({ kind: "subscribe", result: msg.result });
    } else if (p.method === "session/items") {
      out.get(k)?.push({ kind: "page", result: msg.result });
    } else {
      out.get(k)?.push({ kind: "reply", method: p.method, result: msg.result });
    }
  }
  return out;
}

/** Applies one step to a session store. */
export function applyStep(store: SessionStore, step: Step): void {
  switch (step.kind) {
    case "subscribe":
      store.applySubscribeResult(step.result as never);
      return;
    case "event":
      store.applyEvent(step.event);
      return;
    case "page":
      store.applyPage(step.result as never);
      return;
    case "reply":
      store.applyReply(step.method, step.result);
      return;
  }
}

/** A call function answering `session/item` from a recording. */
export function recordedItemCall(t: Transcript): Call & ReturnType<typeof vi.fn> {
  const answers = new Map<string, unknown>();
  const asked = new Map<string, string>();
  for (const r of t.records) {
    if (r.type !== "message") continue;
    const m = (r as MessageRecord).message;
    if (r.dir === "to_server" && m.method === "session/item") {
      asked.set(`${r.client}/${JSON.stringify(m.id)}`, (m.params as { item_id: string }).item_id);
    } else if (r.dir === "to_client" && m.id !== undefined && "result" in m) {
      const itemId = asked.get(`${r.client}/${JSON.stringify(m.id)}`);
      if (itemId !== undefined) answers.set(itemId, m.result);
    }
  }
  return vi.fn((method: string, params: { item_id: string }) => {
    const answer = method === "session/item" ? answers.get(params.item_id) : undefined;
    return answer === undefined
      ? Promise.reject(new Error(`no recorded answer to ${method}`))
      : Promise.resolve(answer);
  }) as unknown as Call & ReturnType<typeof vi.fn>;
}

/** Plays a scenario's steps for one session into a mounted timeline, one act per step. */
export async function playScenario(name: string, key?: string) {
  const t = loadTranscript(name);
  const sessions = scenarioSessions(t);
  const k = key ?? [...sessions.keys()][0];
  const steps = k === undefined ? [] : (sessions.get(k) ?? []);
  const sessionId = (k?.split("/")[1] ?? "ses_none") as SessionId;
  const store = new SessionStore(sessionId);
  const call = recordedItemCall(t);
  const rendered = mount(store, call);
  for (const step of steps) {
    await act(async () => applyStep(store, step));
  }
  return { store, call, rendered, transcript: t };
}

/** A session object from a recording, for views made by hand. */
export function recordedSession(): Session {
  const t = loadTranscript("plain_reply");
  const steps = [...scenarioSessions(t).values()][0] ?? [];
  const sub = steps.find((s) => s.kind === "subscribe");
  return (sub as { result: { session: Session } }).result.session;
}

/** A hand-made view source, starting from `view`. */
export function viewStore(view: SessionView): ValueStore<SessionView> {
  return new ValueStore(view);
}

/** A synced view of `session` with the given parts. */
export function makeView(session: Session, parts: Partial<SessionView>): SessionView {
  const base = emptyView(session.id);
  const turns = parts.turns ?? [];
  let running = null;
  for (const t of turns) if (t.turn.status === "running") running = t.turn;
  const requests = parts.requests ?? [];
  return {
    ...base,
    sync: "synced",
    lastSeq: 0,
    session,
    status: session.status,
    usage: session.usage,
    config: session.config,
    capabilities: session.capabilities,
    runningTurn: running,
    openRequests: requests.filter((r) => r.status === "open"),
    ...parts,
  };
}

/**
 * Gives jsdom a layout: a viewport of `height` px and rows of `row` px, a scroll height
 * that follows the virtualised list's total size, and `scrollTo`. Restored after each test
 * (`restoreMocks`), except `scrollTo`, which is removed by the returned function.
 */
export function fakeLayout(height = 400, row = 40): () => void {
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(height);
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(800);
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(row);
  vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockImplementation(function (
    this: HTMLElement,
  ) {
    const inner = this.firstElementChild;
    const h = inner instanceof HTMLElement ? Number.parseFloat(inner.style.height || "0") : 0;
    return Math.max(h, height);
  });
  const proto = Element.prototype as unknown as Record<string, unknown>;
  const had = Object.hasOwn(proto, "scrollTo");
  proto.scrollTo = function (this: HTMLElement, opts: ScrollToOptions | number, y?: number) {
    const top = typeof opts === "number" ? (y ?? 0) : (opts.top ?? this.scrollTop);
    const max = Math.max(0, this.scrollHeight - this.clientHeight);
    const next = Math.min(Math.max(0, top), max);
    // As in a browser: a scroll event only when the position changes.
    if (next === this.scrollTop) return;
    this.scrollTop = next;
    this.dispatchEvent(new Event("scroll"));
  };
  return () => {
    if (!had) delete proto.scrollTo;
  };
}
