// The recorded scenarios in fixtures/ (see fixtures/README.md), and a server that plays one
// client's side of a transcript over whatever transport the test gives it: each request
// must match the next recorded request by method; it is answered with the recorded
// response (with the caller's id), followed by the recorded notifications up to the next
// request. A `disconnect` mark closes the connection; the client's reconnect continues with
// the next records.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import type { SessionView, Transport } from "@agentcode/client";
import { settle } from "./fake-host";

export const FIXTURES_DIR = join(dirname(fileURLToPath(import.meta.url)), "../../../../fixtures");

export interface MessageRecord {
  type: "message";
  dir: "to_server" | "to_client";
  client: string;
  conn: number;
  message: Record<string, unknown> & { id?: number | string; method?: string; params?: unknown };
}

export interface MarkRecord {
  type: "mark";
  kind: "disconnect" | "closed" | "checkpoint";
  name: string;
  client: string;
  conn: number;
}

export type FixtureRecord = MessageRecord | MarkRecord;

export interface Transcript {
  header: { scenario: string; clients: { label: string; name: string; kind: string }[] };
  records: FixtureRecord[];
}

export interface ClientViews {
  client: string;
  session_id: string;
  final: unknown;
  checkpoints: Record<string, unknown>;
}

export function loadIndex(): {
  scenarios: { name: string; transcript: string; views: string }[];
} {
  return JSON.parse(readFileSync(join(FIXTURES_DIR, "index.json"), "utf8"));
}

export function loadTranscript(file: string): Transcript {
  const lines = readFileSync(join(FIXTURES_DIR, file), "utf8").split("\n").filter(Boolean);
  const [first, ...rest] = lines.map((l) => JSON.parse(l) as { type: string; format?: number });
  if (first?.type !== "header" || first.format !== 1) throw new Error(`${file}: not format 1`);
  return {
    header: first as unknown as Transcript["header"],
    records: rest.filter((r) => r.type === "message" || r.type === "mark") as FixtureRecord[],
  };
}

export function loadViews(file: string): ClientViews[] {
  return (JSON.parse(readFileSync(join(FIXTURES_DIR, file), "utf8")) as { views: ClientViews[] })
    .views;
}

/** A session view in the shape of the fixture view files. */
export function viewJson(view: SessionView): unknown {
  return {
    session_id: view.sessionId,
    sync: view.sync,
    last_seq: view.lastSeq,
    has_older: view.hasOlder,
    status: view.status,
    usage: view.usage,
    session: view.session,
    turns: view.turns.map((t) => ({ turn: t.turn, items: t.items })),
    orphan_items: view.orphans.flatMap((g) => g.items),
    requests: view.requests,
    open_requests: view.openRequests.map((r) => r.id),
  };
}

export class ReplayServer {
  readonly errors: string[] = [];
  private readonly records: FixtureRecord[];
  private pos = 0;
  private current: Transport | undefined;
  private queue: Promise<void> = Promise.resolve();
  private readonly ids = new Map<string, unknown>();
  connections = 0;

  constructor(
    transcript: Transcript,
    client: string,
    private readonly onCheckpoint: (name: string) => void = () => {},
  ) {
    this.records = transcript.records.filter((r) => r.client === client);
  }

  /** Takes the server's end of a new connection. */
  accept(server: Transport): void {
    this.connections += 1;
    this.current = server;
    server.onMessage((text) => {
      this.queue = this.queue.then(() => this.handle(server, text));
    });
  }

  get done(): boolean {
    return this.pos >= this.records.length;
  }

  get next(): FixtureRecord | undefined {
    return this.records[this.pos];
  }

  async idle(): Promise<void> {
    for (let i = 0; i < 5; i++) {
      await this.queue;
      await settle();
    }
  }

  private async handle(server: Transport, text: string): Promise<void> {
    const msg = JSON.parse(text) as { id?: unknown; method?: string };
    if (typeof msg.method !== "string" || msg.id === undefined) return;
    const next = this.records[this.pos];
    if (
      next?.type !== "message" ||
      next.dir !== "to_server" ||
      next.message.method !== msg.method
    ) {
      this.errors.push(`expected ${describe(next)}, got ${msg.method}`);
      return;
    }
    this.ids.set(`${next.conn}/${JSON.stringify(next.message.id)}`, msg.id);
    this.pos += 1;
    await this.play(server);
  }

  private async play(server: Transport): Promise<void> {
    for (;;) {
      const r = this.records[this.pos];
      if (r === undefined) return;
      if (r.type === "message" && r.dir === "to_server") return;
      this.pos += 1;
      if (r.type === "mark") {
        await settle();
        if (r.kind === "checkpoint") this.onCheckpoint(r.name);
        if (r.kind === "disconnect" || r.kind === "closed") {
          server.close(`recorded ${r.kind}`);
          return;
        }
        continue;
      }
      if (server !== this.current || server.state !== "open") return;
      server.send(JSON.stringify(this.substitute(r)));
    }
  }

  private substitute(r: MessageRecord): unknown {
    const m = r.message;
    if (m.id === undefined || typeof m.method === "string") return m;
    const actual = this.ids.get(`${r.conn}/${JSON.stringify(m.id)}`);
    return actual === undefined ? m : { ...m, id: actual };
  }
}

function describe(r: FixtureRecord | undefined): string {
  if (r === undefined) return "the end";
  if (r.type === "mark") return `mark ${r.name}`;
  return `${r.dir} ${String(r.message.method ?? r.message.id)}`;
}
