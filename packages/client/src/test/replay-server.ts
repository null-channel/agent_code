// A test server that plays one client's side of a recorded transcript over in-memory
// transports, like `ac-fixtures-replay`: each request must match the next recorded request
// by method; it is answered with the recorded response (with the caller's id), followed by
// the recorded notifications up to the next request. A `disconnect` mark closes the
// connection; the client's reconnect continues with the next records.

import { memoryConnector } from "../transport/memory.js";
import type { Connector, Transport } from "../transport/transport.js";
import type { FixtureRecord, MessageRecord, Transcript } from "./fixtures.js";

/** Lets every queued microtask and timer of zero delay run. */
export function settle(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

export class ReplayServer {
  readonly connector: Connector;
  /** Requests that did not match, as messages. */
  readonly errors: string[] = [];
  /** Every request received, with its params. */
  readonly received: { method: string; params: unknown }[] = [];
  private readonly records: FixtureRecord[];
  private pos = 0;
  private transport: Transport | undefined;
  private queue: Promise<void> = Promise.resolve();
  private readonly ids = new Map<string, unknown>();

  constructor(
    transcript: Transcript,
    client: string,
    private readonly onCheckpoint: (name: string) => void = () => {},
  ) {
    this.records = transcript.records.filter((r) => r.client === client);
    this.connector = memoryConnector((server) => {
      this.transport = server;
      server.onMessage((text) => {
        this.queue = this.queue.then(() => this.handle(server, text));
      });
    });
  }

  /** True once every record was played. */
  get done(): boolean {
    return this.pos >= this.records.length;
  }

  /** The next record to play: the request it waits for, when it waits for one. */
  get next(): FixtureRecord | undefined {
    return this.records[this.pos];
  }

  /** Waits until the queue of requests is handled. */
  async idle(): Promise<void> {
    for (let i = 0; i < 5; i++) {
      await this.queue;
      await settle();
    }
  }

  private async handle(server: Transport, text: string): Promise<void> {
    const msg = JSON.parse(text) as { id?: unknown; method?: string; params?: unknown };
    if (typeof msg.method !== "string" || msg.id === undefined) return;
    this.received.push({ method: msg.method, params: msg.params });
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

  /** Sends the records up to the next request, handling marks on the way. */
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
      if (server !== this.transport || server.state !== "open") return;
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
