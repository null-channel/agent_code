// Test helpers: load the recorded transcripts and expected views in fixtures/, and map a
// session view to the JSON shape of the view files.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import type { SessionView } from "../store/session-view.js";

/** The repository's fixtures directory. */
export const FIXTURES_DIR = join(dirname(fileURLToPath(import.meta.url)), "../../../../fixtures");

export interface Header {
  type: "header";
  format: number;
  scenario: string;
  clients: { label: string; name: string; kind: string }[];
}

export interface MessageRecord {
  type: "message";
  dir: "to_server" | "to_client";
  client: string;
  conn: number;
  t: number;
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
  header: Header;
  records: FixtureRecord[];
}

export interface ClientViews {
  client: string;
  session_id: string;
  final: unknown;
  checkpoints: Record<string, unknown>;
}

export interface ViewFile {
  scenario: string;
  views: ClientViews[];
}

export interface ScenarioIndex {
  format: number;
  scenarios: { name: string; transcript: string; views: string }[];
}

export function loadIndex(): ScenarioIndex {
  return JSON.parse(readFileSync(join(FIXTURES_DIR, "index.json"), "utf8")) as ScenarioIndex;
}

export function loadTranscript(file: string): Transcript {
  const lines = readFileSync(join(FIXTURES_DIR, file), "utf8").split("\n").filter(Boolean);
  const [first, ...rest] = lines.map((l) => JSON.parse(l) as { type: string });
  if (first?.type !== "header" || (first as Header).format !== 1) {
    throw new Error(`${file}: not a format 1 transcript`);
  }
  return {
    header: first as Header,
    records: rest.filter((r) => r.type === "message" || r.type === "mark") as FixtureRecord[],
  };
}

export function loadViews(file: string): ViewFile {
  return JSON.parse(readFileSync(join(FIXTURES_DIR, file), "utf8")) as ViewFile;
}

/** A session view in the shape of the fixture view files (docs: fixtures/README.md). */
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
