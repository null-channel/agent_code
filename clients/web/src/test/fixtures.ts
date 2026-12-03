// Loads the recorded transcripts and expected views in the repository's fixtures/.

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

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
  readonly scenario: string;
  readonly records: readonly FixtureRecord[];
}

export function loadTranscript(scenario: string): Transcript {
  const lines = readFileSync(join(FIXTURES_DIR, `${scenario}.jsonl`), "utf8")
    .split("\n")
    .filter(Boolean)
    .map((l) => JSON.parse(l) as { type: string });
  return {
    scenario,
    records: lines.filter((r) => r.type === "message" || r.type === "mark") as FixtureRecord[],
  };
}

export interface ExpectedView {
  client: string;
  session_id: string;
  final: {
    turns: { turn: unknown; items: { kind: string; text?: string }[] }[];
    requests: unknown[];
  };
}

export function loadViews(scenario: string): ExpectedView[] {
  const file = JSON.parse(readFileSync(join(FIXTURES_DIR, `${scenario}.view.json`), "utf8")) as {
    views: ExpectedView[];
  };
  return file.views;
}
