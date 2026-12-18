import type {
  AnyEvent,
  AnyItem,
  Event,
  Item,
  Session,
  SessionId,
  SessionSnapshot,
  Turn,
} from "@agentcode/protocol";
import { describe, expect, it } from "vitest";
import { loadTranscript, loadViews, type MessageRecord } from "../test/fixtures.js";
import { key, runTranscript } from "../test/run-transcript.js";
import { SessionStore } from "./session-store.js";
import { getItem, inProgressItems } from "./session-view.js";

const SID = "ses_0001" as SessionId;
const TS = "2026-01-01T00:00:00.000Z";

function at(sec: number): string {
  return `2026-01-01T00:00:${String(sec).padStart(2, "0")}.000Z`;
}

function session(): Session {
  return {
    id: SID,
    project_id: "prj_0001",
    agent_id: "mock",
    archived: false,
    status: "running",
    workspace: { mode: "in_place", path: "/p" },
    config: {},
    capabilities: {} as Session["capabilities"],
    usage: {},
    last_seq: 0,
    created_at: TS,
    updated_at: TS,
  };
}

function turn(index: number, status: Turn["status"] = "completed"): Turn {
  return {
    id: `trn_${index}`,
    session_id: SID,
    index,
    status,
    started_at: at(index * 10),
    usage: {},
  };
}

function message(id: string, turnId: string, sec: number, status = "completed"): Item {
  return {
    id: `itm_${id}`,
    turn_id: turnId as Item["turn_id"],
    kind: "agent_message",
    status,
    text: `text ${id}`,
    created_at: at(sec),
  } as Item;
}

function snapshot(extra: Partial<SessionSnapshot> = {}): SessionSnapshot {
  return {
    session: session(),
    turns: [turn(0), turn(1, "running")],
    items: [message("a", "trn_0", 1), message("b", "trn_1", 11)],
    in_flight: [message("c", "trn_1", 12, "in_progress")],
    requests: [],
    last_seq: 10,
    has_older: false,
    ...extra,
  };
}

function ev(type: string, data: unknown, seq?: number): AnyEvent {
  const e: AnyEvent = { scope: "session", session_id: SID, ts: TS, type, data };
  if (seq !== undefined) e.seq = seq;
  return e;
}

function synced(): SessionStore {
  const store = new SessionStore(SID);
  expect(store.applySubscribeResult({ mode: "snapshot", ...snapshot() })).toBe("changed");
  return store;
}

describe("session store: identity", () => {
  it("tracks each reported limit without changing the single-limit wire view", () => {
    const store = synced();
    const weekly = { limit: "1w", status: "allowed", used_fraction: 0.3 };
    store.applySubscribeResult({
      mode: "snapshot",
      ...snapshot({ session: { ...session(), rate_limit: weekly } }),
    });
    expect(store.getSnapshot().rateLimits).toEqual([weekly]);
    const short = { limit: "5h", status: "warning", used_fraction: 0.87 };
    store.applyEvent(ev("rate_limit.updated", { info: short }));
    const updated = { ...weekly, used_fraction: 0.4 };
    store.applyEvent(ev("rate_limit.updated", { info: updated }));
    expect(store.getSnapshot().session?.rate_limit).toEqual(updated);
    expect(store.getSnapshot().rateLimits).toEqual([
      { ...updated, reportedAt: TS },
      { ...short, reportedAt: TS },
    ]);
    expect(store.applyEvent(ev("rate_limit.updated", { info: updated }))).toBe("unchanged");
    store.applySubscribeResult({ mode: "snapshot", ...snapshot() });
    expect(store.getSnapshot().rateLimits).toEqual([]);
  });

  it("keeps the view's identity when nothing changes, and does not notify", () => {
    const store = synced();
    const before = store.getSnapshot();
    let calls = 0;
    store.subscribe(() => {
      calls += 1;
    });
    expect(
      store.applyEvent(ev("item.delta", { item_id: "itm_zzz", channel: "text", text: "x" })),
    ).toBe("unchanged");
    expect(
      store.applyEvent(ev("item.delta", { item_id: "itm_a", channel: "text", text: "x" })),
    ).toBe("unchanged");
    expect(store.applyEvent(ev("turn.started", { turn: turn(1, "running") }, 5))).toBe("duplicate");
    expect(store.applySubscribeResult({ mode: "snapshot", ...snapshot() })).toBe("changed");
    expect(store.getSnapshot()).toBe(before);
    expect(calls).toBe(0);
  });

  it("changes only the parts a delta touches", () => {
    const store = synced();
    const before = store.getSnapshot();
    let calls = 0;
    store.subscribe(() => {
      calls += 1;
    });
    store.applyEvent(ev("item.delta", { item_id: "itm_c", channel: "text", text: " more" }));
    const after = store.getSnapshot();
    expect(calls).toBe(1);
    expect(after).not.toBe(before);
    expect(after.turns[0]).toBe(before.turns[0]);
    expect(after.turns[1]).not.toBe(before.turns[1]);
    expect(after.turns[1]?.items[0]).toBe(before.turns[1]?.items[0]);
    expect(after.session).toBe(before.session);
    expect(after.requests).toBe(before.requests);
    expect((getItem(after, "itm_c") as { text: string }).text).toBe("text c more");
  });

  it("keeps unchanged parts across a durable event", () => {
    const store = synced();
    const before = store.getSnapshot();
    store.applyEvent(ev("item.completed", { item: message("c", "trn_1", 12) }, 11));
    const after = store.getSnapshot();
    expect(after.turns[0]).toBe(before.turns[0]);
    expect(after.session?.last_seq).toBe(11);
    expect(after.capabilities).toBe(before.capabilities);
    expect(after.usage).toBe(before.usage);
    expect(inProgressItems(after)).toEqual([]);
    expect(inProgressItems(before).map((i) => i.id)).toEqual(["itm_c"]);
  });
});

describe("session store: rules", () => {
  it("groups interleaved snapshot items and keeps replacement and orphan semantics", () => {
    const store = new SessionStore(SID);
    const a = message("a", "trn_1", 11);
    const b = message("b", "trn_0", 1);
    const c = message("c", "trn_1", 13);
    const items = [a, b, c];
    store.applySubscribeResult({ mode: "snapshot", ...snapshot({ items, in_flight: [] }) });
    expect(store.getSnapshot().turns.map((t) => t.items)).toEqual([[b], [a, c]]);

    const moved = message("a", "trn_0", 2);
    const orphan = message("d", "trn_9", 15);
    store.applySubscribeResult({
      mode: "snapshot",
      ...snapshot({ items: [...items, moved, orphan], in_flight: [] }),
    });
    expect(store.getSnapshot().turns.map((t) => t.items)).toEqual([[b, moved], [c]]);
    expect(store.getSnapshot().orphans).toEqual([{ turnId: "trn_9", items: [orphan] }]);
  });

  it("places in_flight items after held items created no later", () => {
    const store = new SessionStore(SID);
    store.applySubscribeResult({
      mode: "snapshot",
      ...snapshot({
        items: [message("a", "trn_1", 11), message("b", "trn_1", 15)],
        in_flight: [message("c", "trn_1", 12, "in_progress")],
      }),
    });
    expect(store.getSnapshot().turns[1]?.items.map((i) => i.id)).toEqual([
      "itm_a",
      "itm_c",
      "itm_b",
    ]);
  });

  it("skips unknown event types but advances the cursor", () => {
    const store = synced();
    const before = store.getSnapshot();
    expect(store.applyEvent(ev("thing.happened", { x: 1 }, 11))).toBe("skipped");
    expect(store.getSnapshot().lastSeq).toBe(11);
    expect(store.getSnapshot().turns).toBe(before.turns);
    expect(store.applyEvent(ev("thing.flickered", { x: 1 }))).toBe("skipped");
    expect(store.skipEvent(12)).toBe("skipped");
    expect(store.getSnapshot().lastSeq).toBe(12);
    // A known type with malformed data is skipped the same way.
    expect(store.applyEvent(ev("item.started", null, 13))).toBe("skipped");
    expect(store.getSnapshot().lastSeq).toBe(13);
  });

  it("keeps the last workspace.pushed, advancing the cursor, and keeps it across a snapshot", () => {
    const store = synced();
    expect(store.getSnapshot().lastPush).toBeNull();
    const failed = { branch: "main", pushed: false, automatic: true, error: "rejected" };
    expect(store.applyEvent(ev("workspace.pushed", failed, 11))).toBe("changed");
    expect(store.getSnapshot().lastSeq).toBe(11);
    expect(store.getSnapshot().lastPush).toEqual({ ...failed, at: TS });
    const ok = { branch: "main", commit: "abc", pushed: true };
    expect(store.applyEvent(ev("workspace.pushed", ok, 12))).toBe("changed");
    expect(store.getSnapshot().lastPush).toEqual({ ...ok, at: TS });
    store.applySubscribeResult({ mode: "snapshot", ...snapshot({ last_seq: 20 }) });
    expect(store.getSnapshot().lastPush).toEqual({ ...ok, at: TS });
    expect(store.getSnapshot().lastSeq).toBe(20);
  });

  it("marks the session unreachable until a subscribe result arrives", () => {
    const store = synced();
    store.setUnreachable("mch_a");
    expect(store.getSnapshot().unreachable).toEqual({ machineId: "mch_a" });
    const marked = store.getSnapshot();
    store.setUnreachable("mch_a");
    expect(store.getSnapshot()).toBe(marked);
    store.applySubscribeResult({ mode: "replay", events: [], in_flight: [], last_seq: 10 });
    expect(store.getSnapshot().unreachable).toBeNull();
    store.setUnreachable(null);
    expect(store.getSnapshot().unreachable).toEqual({ machineId: null });
    store.applySubscribeResult({ mode: "snapshot", ...snapshot() });
    expect(store.getSnapshot().unreachable).toBeNull();
  });

  it("keeps items of an unknown kind, ignores deltas to them, and replaces them on completion", () => {
    const store = synced();
    const odd = {
      id: "itm_odd",
      turn_id: "trn_1",
      kind: "hologram",
      status: "in_progress",
      created_at: at(13),
      shape: "cube",
    } as unknown as AnyItem;
    expect(store.applyEvent(ev("item.started", { item: odd }, 11))).toBe("changed");
    expect(
      store.applyEvent(ev("item.delta", { item_id: "itm_odd", channel: "text", text: "x" })),
    ).toBe("unchanged");
    expect(getItem(store.getSnapshot(), "itm_odd" as AnyItem["id"])).toEqual(odd);
    store.applyEvent(ev("item.completed", { item: { ...odd, status: "completed" } }, 12));
    expect(getItem(store.getSnapshot(), "itm_odd" as AnyItem["id"])?.status).toBe("completed");
  });

  it("accepts an item for a turn that already completed", () => {
    const store = synced();
    store.applyEvent(ev("item.started", { item: message("late", "trn_0", 30, "in_progress") }, 11));
    expect(store.getSnapshot().turns[0]?.items.map((i) => i.id)).toEqual(["itm_a", "itm_late"]);
  });

  it("does not reopen a final item, and applies deltas only to items in progress", () => {
    const store = synced();
    store.applyEvent(ev("item.started", { item: message("a", "trn_0", 1, "in_progress") }, 11));
    expect(getItem(store.getSnapshot(), "itm_a")?.status).toBe("completed");
  });

  it("marks rewound turns and keeps them", () => {
    const store = synced();
    store.applyEvent(ev("turns.rewound", { turn_ids: ["trn_1"], rewound_at: at(50) }, 11));
    const view = store.getSnapshot();
    expect(view.turns).toHaveLength(2);
    expect(view.turns[1]?.turn.rewound_at).toBe(at(50));
    expect(view.turns[0]?.turn.rewound_at).toBeUndefined();
  });

  it("stops durable events at a gap until a resubscribe, while ephemeral ones still apply", () => {
    const store = synced();
    expect(store.applyEvent(ev("item.completed", { item: message("c", "trn_1", 12) }, 12))).toBe(
      "needs_resync",
    );
    expect(store.getSnapshot().sync).toEqual({ gap: { expected: 11, got: 12 } });
    expect(store.getSnapshot().lastSeq).toBe(10);
    store.applyEvent(ev("item.delta", { item_id: "itm_c", channel: "text", text: "!" }));
    expect((getItem(store.getSnapshot(), "itm_c") as { text: string }).text).toBe("text c!");
    store.applySubscribeResult({
      mode: "replay",
      events: [
        ev("session.updated", { title: "t" }, 11) as Event,
        ev("item.completed", { item: message("c", "trn_1", 12) }, 12) as Event,
      ],
      in_flight: [],
      last_seq: 12,
    });
    expect(store.getSnapshot().sync).toBe("synced");
    expect(store.getSnapshot().session?.title).toBe("t");
  });

  it("marks sync.lost until the resubscribe's replay", () => {
    const store = synced();
    expect(store.applyEvent(ev("sync.lost", { reason: "slow" }))).toBe("needs_resync");
    expect(store.getSnapshot().sync).toBe("lost");
    store.applySubscribeResult({
      mode: "replay",
      events: [],
      in_flight: [{ ...message("c", "trn_1", 12, "in_progress"), text: "partial" } as Item],
      last_seq: 10,
    });
    const view = store.getSnapshot();
    expect(view.sync).toBe("synced");
    expect((getItem(view, "itm_c") as { text: string }).text).toBe("partial");
  });

  it("needs a snapshot before a replay or events", () => {
    const store = new SessionStore(SID);
    expect(
      store.applyEvent(ev("item.delta", { item_id: "itm_c", channel: "text", text: "!" })),
    ).toBe("not_synced");
    expect(
      store.applySubscribeResult({ mode: "replay", events: [], in_flight: [], last_seq: 3 }),
    ).toBe("not_synced");
    expect(store.applySubscribeResult({ mode: "future" } as never)).toBe("needs_resync");
    expect(store.getSnapshot().sync).toBe("empty");
  });

  it("ignores events of other sessions", () => {
    const store = synced();
    expect(
      store.applyEvent({ ...ev("session.updated", { title: "x" }, 11), session_id: "ses_9" }),
    ).toBe("wrong_session");
  });

  it("holds items whose turn is not held as orphans until the turn arrives", () => {
    const store = synced();
    store.applyEvent(ev("item.started", { item: message("o", "trn_9", 40, "in_progress") }, 11));
    expect(store.getSnapshot().orphans).toEqual([
      { turnId: "trn_9", items: [message("o", "trn_9", 40, "in_progress")] },
    ]);
    store.applyEvent(ev("turn.started", { turn: { ...turn(9, "running") } }, 12));
    const view = store.getSnapshot();
    expect(view.orphans).toEqual([]);
    expect(view.turns.at(-1)?.items.map((i) => i.id)).toEqual(["itm_o"]);
    expect(view.runningTurn?.id).toBe("trn_9");
  });
});

describe("session store: paging", () => {
  it("reads item IDs a bounded number of times across snapshot and page loads", () => {
    const store = new SessionStore(SID);
    let reads = 0;
    const items = Array.from({ length: 512 }, (_, i) => {
      const item = message(String(i), "trn_0", 1);
      return {
        ...item,
        get id() {
          reads++;
          return item.id;
        },
      };
    });
    store.applySubscribeResult({ mode: "snapshot", ...snapshot({ items, in_flight: [] }) });
    store.applyPage({ turns: [], items, requests: [], has_older: false });
    expect(store.getSnapshot().turns[0]?.items).toHaveLength(items.length);
    expect(reads).toBeLessThan(items.length * 10);
  });

  it("keeps the first page copy of new IDs and the held copy of overlapping IDs", () => {
    const store = new SessionStore(SID);
    const held = message("held", "trn_1", 16);
    const older = message("older", "trn_1", 12);
    const first = message("first", "trn_0", 1);
    store.applySubscribeResult({
      mode: "snapshot",
      ...snapshot({ turns: [turn(1), turn(2)], items: [held], in_flight: [], has_older: true }),
    });
    const before = store.getSnapshot();
    const page = {
      turns: [turn(0), turn(1, "running")],
      items: [first, message("first", "trn_1", 11), older, message("held", "trn_1", 14)],
      requests: [],
      has_older: false,
    };
    store.applyPage(page);
    const after = store.getSnapshot();
    expect(after.turns.map((t) => t.items)).toEqual([[first], [older, held], []]);
    expect(after.turns[1]?.turn).toBe(before.turns[0]?.turn);
    expect(after.turns[2]).toBe(before.turns[1]);
    expect(before.turns[0]?.items).toEqual([held]);
    store.applyPage(page);
    expect(store.getSnapshot()).toBe(after);
  });

  it("adopts an orphan when its turn is paged in, keeping held content", () => {
    const store = synced();
    const orphan = message("orphan", "trn_9", 15, "in_progress");
    store.applyEvent(ev("item.started", { item: orphan }, 11));
    const older = message("older", "trn_9", 13);
    store.applyPage({
      turns: [turn(9)],
      items: [older, message("orphan", "trn_9", 14)],
      requests: [],
      has_older: false,
    });
    expect(store.getSnapshot().orphans).toEqual([]);
    expect(store.getSnapshot().turns.at(-1)?.items).toEqual([older, orphan]);
  });

  it("pages back from the oldest held item of a partial turn", () => {
    const t = loadTranscript("paging.jsonl");
    const run = runTranscript(t);
    const k = run.order.find(([c]) => c !== "a") ?? run.order[0];
    const store = run.stores.get(key(...(k as [string, string]))) as SessionStore;
    expect(store.getSnapshot().hasOlder).toBe(false);
    expect(store.olderPageParams(2)).toBeUndefined();

    // Replay only the subscribe of that client to see the first page's cursor.
    const first = new SessionStore(store.sessionId);
    const sub = t.records.find(
      (r): r is MessageRecord =>
        r.type === "message" &&
        r.client === k?.[0] &&
        r.dir === "to_client" &&
        (r.message.result as { mode?: string } | undefined)?.mode === "snapshot" &&
        (r.message.result as { has_older?: boolean }).has_older === true,
    );
    first.applySubscribeResult(sub?.message.result as never);
    const view = first.getSnapshot();
    expect(view.hasOlder).toBe(true);
    expect(first.olderPageParams(2)).toEqual({
      session_id: store.sessionId,
      limit: 2,
      before_item: view.turns[0]?.items[0]?.id,
    });
  });
});

describe("session store: replies", () => {
  it("ends the same whether a reply arrives before or after the events it caused", () => {
    const t = loadTranscript("permission_allowed.jsonl");
    const expected = loadViews("permission_allowed.view.json").views[0];
    const after = runTranscript(t, true);
    expect(after.finals.get(key("a", SID))).toEqual(expected?.final);

    // Whatever order the transcript recorded, build both: the reply directly
    // after its request, and the reply after the event it caused.
    const records = t.records.slice();
    const reqIndex = records.findIndex(
      (r) =>
        r.type === "message" && r.dir === "to_server" && r.message.method === "request/respond",
    );
    const req = records[reqIndex] as MessageRecord;
    const replyIndex = records.findIndex(
      (r, i) =>
        i > reqIndex &&
        r.type === "message" &&
        r.dir === "to_client" &&
        r.client === req.client &&
        r.message.id === req.message.id,
    );
    expect(replyIndex).toBeGreaterThan(reqIndex);
    const reply = records[replyIndex] as MessageRecord;
    const rest = records.filter((_, i) => i !== replyIndex);
    const resolvedIndex = rest.findIndex(
      (r, i) =>
        i > reqIndex &&
        r.type === "message" &&
        r.dir === "to_client" &&
        r.client === req.client &&
        r.message.method === "event" &&
        (r.message as { params?: { type?: string } }).params?.type === "request.resolved",
    );
    expect(resolvedIndex).toBeGreaterThan(reqIndex);
    const replyFirst = rest.slice();
    replyFirst.splice(reqIndex + 1, 0, reply);
    const replyLast = rest.slice();
    replyLast.splice(resolvedIndex + 1, 0, reply);
    for (const order of [replyFirst, replyLast]) {
      const ordered = runTranscript({ header: t.header, records: order }, true);
      expect(ordered.finals.get(key("a", SID))).toEqual(expected?.final);
    }

    // The early reply resolved the request before its event arrived.
    const store = new SessionStore(SID);
    const run = runTranscript(
      { header: t.header, records: replyFirst.slice(0, reqIndex + 2) },
      true,
    );
    const view = (run.stores.get(key("a", SID)) as SessionStore).getSnapshot();
    expect(view.openRequests).toEqual([]);
    expect(store.applyReply("request/respond", { request: { id: "req_x" } })).toBe("unchanged");
  });
});
