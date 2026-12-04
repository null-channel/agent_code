// Checks a session's event sequence against the ordering rules in
// crates/ac-driver-api/src/driver.rs ("Ordering guarantees a driver gives"). A subset of the
// Rust conformance kit, for TypeScript driver tests.

import type { DriverEvent } from "@agentcode/protocol";
import { isFinalStatus } from "./items.js";

/** Returns one sentence per broken rule; empty when the sequence is valid. */
export function checkEventSequence(events: readonly DriverEvent[]): string[] {
  const problems: string[] = [];
  const turns = new Set<string>();
  const started = new Set<string>();
  const completed = new Set<string>();
  const open = new Map<string, { turn: string | undefined }>();
  const requests = new Set<string>();
  const openRequests = new Set<string>();
  let turn: string | undefined;
  let dead = false;
  let titled = false;

  events.forEach((event, index) => {
    const at = `event ${index} (${event.type})`;
    if (dead) problems.push(`${at}: after fatal`);
    if (index === 0 && event.type !== "ready") problems.push(`${at}: the first event is not ready`);
    if (index > 0 && event.type === "ready") problems.push(`${at}: ready sent twice`);
    switch (event.type) {
      case "turn_started":
        if (turn !== undefined) problems.push(`${at}: turn ${turn} still running`);
        if (turns.has(event.turn_id)) problems.push(`${at}: turn id reused`);
        for (const [id, o] of open) {
          if (o.turn === undefined) problems.push(`${at}: item ${id} from outside a turn open`);
        }
        turns.add(event.turn_id);
        turn = event.turn_id;
        break;
      case "turn_completed":
        if (event.turn_id !== turn) problems.push(`${at}: turn ${event.turn_id} is not running`);
        for (const [id, o] of open) {
          if (o.turn === turn) problems.push(`${at}: item ${id} still in progress`);
        }
        turn = undefined;
        break;
      case "item_started": {
        const item = event.item;
        if (item.kind === "user_message") problems.push(`${at}: user_message item`);
        if (started.has(item.id) || completed.has(item.id))
          problems.push(`${at}: id ${item.id} reused`);
        if (
          item.parent_id !== undefined &&
          !started.has(item.parent_id) &&
          !completed.has(item.parent_id)
        ) {
          problems.push(`${at}: parent ${item.parent_id} never seen`);
        }
        started.add(item.id);
        open.set(item.id, { turn });
        break;
      }
      case "item_delta":
      case "item_updated":
        if (!open.has(event.item_id)) problems.push(`${at}: item ${event.item_id} not in progress`);
        if (
          event.type === "item_updated" &&
          event.patch.status !== undefined &&
          isFinalStatus(event.patch.status)
        ) {
          problems.push(`${at}: final status in an update`);
        }
        break;
      case "item_completed": {
        const id = event.item.id;
        if (completed.has(id)) problems.push(`${at}: item ${id} completed twice`);
        if (event.item.kind === "user_message") problems.push(`${at}: user_message item`);
        completed.add(id);
        open.delete(id);
        break;
      }
      case "request_opened":
        if (requests.has(event.request.id)) problems.push(`${at}: request id reused`);
        requests.add(event.request.id);
        openRequests.add(event.request.id);
        break;
      case "request_withdrawn":
        if (!openRequests.has(event.request_id)) {
          problems.push(`${at}: request ${event.request_id} is not open`);
        }
        openRequests.delete(event.request_id);
        break;
      case "usage":
        if (event.usage.duration_ms !== undefined || event.usage.changes !== undefined) {
          problems.push(`${at}: usage carries server-measured fields`);
        }
        break;
      case "session_title":
        if (event.title.trim() === "") problems.push(`${at}: empty title`);
        if (titled) problems.push(`${at}: session named twice`);
        if (event.usage?.duration_ms !== undefined || event.usage?.changes !== undefined) {
          problems.push(`${at}: usage carries server-measured fields`);
        }
        titled = true;
        break;
      case "fatal":
        dead = true;
        break;
      default:
        break;
    }
  });
  return problems;
}
