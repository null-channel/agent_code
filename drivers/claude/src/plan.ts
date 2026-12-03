// Claude's plan: the todo list it keeps with `TodoWrite` (the whole list each time) or with
// the task tools (`TaskCreate` adds one, `TaskUpdate` changes one). The session keeps the list;
// each turn that changes it shows it as one `plan` item.

import type { PlanEntry, PlanEntryStatus } from "@agentcode/protocol";

interface Entry {
  id: string | undefined;
  text: string;
  status: PlanEntryStatus;
}

type Input = Record<string, unknown>;

/** The session's plan. Each method returns true when the plan changed. */
export class PlanTracker {
  private entries: Entry[] = [];

  /** The plan as protocol entries. */
  get planEntries(): PlanEntry[] {
    return this.entries.map((e) => ({ text: e.text, status: e.status }));
  }

  /** A `TodoWrite` call's input replaces the list. */
  todoWrite(input: Input): boolean {
    const todos = input.todos;
    if (!Array.isArray(todos)) return false;
    this.entries = todos
      .filter((t): t is Input => typeof t === "object" && t !== null)
      .map((t) => ({
        id: undefined,
        text: typeof t.content === "string" ? t.content : "",
        status: toStatus(t.status),
      }));
    return true;
  }

  /** A finished `TaskCreate` call: its structured output names the new task. */
  taskCreated(structured: unknown): boolean {
    const task = (structured as { task?: { id?: unknown; subject?: unknown } } | undefined)?.task;
    if (task === undefined || typeof task.id !== "string" || typeof task.subject !== "string") {
      return false;
    }
    this.entries.push({ id: task.id, text: task.subject, status: "pending" });
    return true;
  }

  /** A `TaskUpdate` call's input changes one task (`deleted` removes it). */
  taskUpdate(input: Input): boolean {
    const id = input.taskId;
    const entry = this.entries.find((e) => e.id !== undefined && e.id === id);
    if (entry === undefined) return false;
    if (input.status === "deleted") {
      this.entries = this.entries.filter((e) => e !== entry);
      return true;
    }
    if (typeof input.subject === "string") entry.text = input.subject;
    if (typeof input.status === "string") entry.status = toStatus(input.status);
    return true;
  }
}

function toStatus(value: unknown): PlanEntryStatus {
  return value === "in_progress" || value === "completed" ? value : "pending";
}
