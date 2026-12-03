// Claude's tools as `tool_call` items: a kind chosen from the tool, a one-line title, the files
// it touches, and what it shows (a diff for edits, a terminal block for commands, text for the
// rest). Tool names are Claude's own (`Bash`, `Edit`, `mcp__server__tool`, ...).

import type {
  ToolCallItem,
  ToolContent,
  ToolInfo,
  ToolKind,
  ToolLocation,
} from "@agentcode/protocol";
import { describeCall, mcpParts, oneLine } from "./describe.js";

type Input = Record<string, unknown>;

const KINDS: Record<string, ToolKind> = {
  Read: "read",
  NotebookRead: "read",
  Edit: "edit",
  MultiEdit: "edit",
  Write: "edit",
  NotebookEdit: "edit",
  Bash: "execute",
  BashOutput: "execute",
  KillShell: "execute",
  Monitor: "execute",
  Glob: "search",
  Grep: "search",
  LS: "search",
  WebFetch: "fetch",
  WebSearch: "fetch",
  Agent: "subagent",
  Task: "subagent",
  TodoWrite: "think",
  TaskCreate: "think",
  TaskUpdate: "think",
  TaskGet: "think",
  TaskList: "think",
  ExitPlanMode: "think",
  EnterPlanMode: "think",
};

/** The tool's kind. */
export function toolKind(name: string): ToolKind {
  if (name.startsWith("mcp__")) return "mcp";
  return KINDS[name] ?? "other";
}

function str(input: Input | undefined, key: string): string | undefined {
  const v = input?.[key];
  return typeof v === "string" ? v : undefined;
}

/** The tool's display name: Claude's name, or `server/tool` for an MCP tool. */
export function toolName(name: string): string {
  if (!name.startsWith("mcp__")) return name;
  const { server, tool } = mcpParts(name);
  return server === tool ? server : `${server}/${tool}`;
}

/** The longest value a title shows before it is cut. */
const TITLE_MAX = 160;

/**
 * `prefix` and `value` as one line. A value with several lines or cut short says so, because the
 * title never carries all of it: the request's description and the item's content do.
 */
function titled(prefix: string, value: string, quote = false): string {
  const { text, cut } = oneLine(value, TITLE_MAX);
  const lines = value.split(/\r\n|\r|\n/).length;
  const shown = quote ? `\`${text}\`` : text;
  if (cut) return `${prefix} ${shown} (shortened, ${lines} ${lines === 1 ? "line" : "lines"})`;
  if (lines > 1) return `${prefix} ${shown} (${lines} lines)`;
  return `${prefix} ${shown}`;
}

/** A one-line description of this call, when the input says enough. */
export function toolTitle(name: string, input: Input | undefined): string | undefined {
  const path = str(input, "file_path") ?? str(input, "notebook_path");
  const of = (key: string, prefix: string) => {
    const v = str(input, key);
    return v === undefined ? undefined : titled(prefix, v);
  };
  switch (name) {
    case "Bash": {
      const command = str(input, "command");
      return command === undefined ? undefined : titled("Run", command, true);
    }
    case "Read":
      return path === undefined ? undefined : titled("Read", path);
    case "Edit":
    case "MultiEdit":
    case "NotebookEdit":
      return path === undefined ? undefined : titled("Edit", path);
    case "Write":
      return path === undefined ? undefined : titled("Write", path);
    case "Glob":
      return of("pattern", "Find files matching");
    case "Grep":
      return of("pattern", "Search for");
    case "WebFetch":
      return of("url", "Fetch");
    case "WebSearch":
      return of("query", "Search the web for");
    case "Agent":
    case "Task": {
      const d = str(input, "description");
      return d === undefined ? "Run a subagent" : oneLine(d, TITLE_MAX).text;
    }
    case "TodoWrite":
    case "TaskCreate":
    case "TaskUpdate":
      return "Update the plan";
    case "AskUserQuestion":
      return "Ask a question";
    case "ExitPlanMode":
      return "Present the plan";
    default:
      return name.startsWith("mcp__") ? oneLine(toolName(name), TITLE_MAX).text : undefined;
  }
}

/** Tool info for an item. */
export function toolInfo(name: string, input: Input | undefined): ToolInfo {
  const info: ToolInfo = { kind: toolKind(name), name: toolName(name) };
  const title = toolTitle(name, input);
  if (title !== undefined) info.title = title;
  return info;
}

/** What a tool call in progress shows, from its input. */
export function toolCallBody(name: string, input: Input | undefined): ToolCallItem {
  const body: ToolCallItem = {
    tool: toolInfo(name, input),
    content: [],
    locations: locations(name, input),
  };
  if (input !== undefined) body.input = input;
  const path = str(input, "file_path");
  if (name === "Bash" && str(input, "command") !== undefined) {
    body.content = [
      { type: "terminal", command: str(input, "command") ?? "", output: "", truncated: false },
    ];
  } else if (name === "Edit" && path !== undefined) {
    body.content = [
      diffBlock(path, str(input, "old_string") ?? "", str(input, "new_string") ?? ""),
    ];
  } else if (name === "MultiEdit" && path !== undefined && Array.isArray(input?.edits)) {
    body.content = (input.edits as Input[]).map((e) =>
      diffBlock(path, str(e, "old_string") ?? "", str(e, "new_string") ?? ""),
    );
  } else if (name === "Write" && path !== undefined) {
    body.content = [diffBlock(path, "", str(input, "content") ?? "")];
  } else if (name === "ExitPlanMode" && str(input, "plan") !== undefined) {
    body.content = [{ type: "text", text: str(input, "plan") ?? "", truncated: false }];
  } else if (
    input !== undefined &&
    (!SELF_EXPLAINED.has(toolKind(name)) || name === "ExitPlanMode")
  ) {
    // Everything else a person may be asked to approve: the call in full, as text.
    body.content = [{ type: "text", text: describeCall(name, input), truncated: false }];
  }
  return body;
}

/** Kinds whose title and locations say all there is: reads, searches and plan updates. */
const SELF_EXPLAINED: ReadonlySet<ToolKind> = new Set<ToolKind>(["read", "search", "think"]);

function locations(name: string, input: Input | undefined): ToolLocation[] {
  const path = str(input, "file_path") ?? str(input, "notebook_path");
  if (path === undefined) return [];
  const offset = input?.offset;
  if (name === "Read" && typeof offset === "number" && offset > 0) return [{ path, line: offset }];
  return [{ path }];
}

/** What came back from a tool: the `tool_result` block and the structured output. */
export interface ToolOutcome {
  /** The `tool_result` content: a string or content blocks. */
  content: unknown;
  /** The tool failed. */
  isError: boolean;
  /** The SDK's structured `tool_use_result`, when it belongs to this call alone. */
  structured: unknown;
}

/** The text in a `tool_result` content value. */
export function resultText(content: unknown): string {
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";
  return content
    .map((b) =>
      typeof b === "object" && b !== null && (b as Input).type === "text"
        ? str(b as Input, "text")
        : undefined,
    )
    .filter((t): t is string => t !== undefined)
    .join("\n");
}

/** What a finished tool call shows. */
export function toolResultBody(
  name: string,
  input: Input | undefined,
  outcome: ToolOutcome,
): ToolCallItem {
  const body = toolCallBody(name, input);
  const text = resultText(outcome.content);
  const s =
    typeof outcome.structured === "object" && outcome.structured !== null
      ? (outcome.structured as Input)
      : undefined;
  if (name === "Bash" && body.content[0]?.type === "terminal") {
    const stdout = str(s, "stdout");
    const stderr = str(s, "stderr");
    const output =
      stdout !== undefined
        ? [stdout, stderr].filter((t) => t !== undefined && t !== "").join("\n")
        : text;
    const terminal: ToolContent = { ...body.content[0], output };
    const exit = /^Exit code (\d+)/.exec(text)?.[1];
    if (exit !== undefined) terminal.exit_code = Number(exit);
    else if (!outcome.isError && s !== undefined && s.interrupted === false) terminal.exit_code = 0;
    body.content = [terminal];
    return body;
  }
  if ((name === "Edit" || name === "Write" || name === "MultiEdit") && !outcome.isError) {
    const patched = patchBlock(s);
    if (patched !== undefined) body.content = [patched];
    return body;
  }
  if (name === "Agent" || name === "Task") {
    const report = agentReport(s) ?? text;
    if (report !== "") body.content = [{ type: "text", text: report, truncated: false }];
    return body;
  }
  if (name === "Read" && !outcome.isError) return body;
  if (text !== "") body.content = [...body.content, { type: "text", text, truncated: false }];
  return body;
}

function agentReport(s: Input | undefined): string | undefined {
  if (s === undefined || !Array.isArray(s.content)) return undefined;
  const text = resultText(s.content);
  return text === "" ? undefined : text;
}

interface Hunk {
  oldStart: number;
  oldLines: number;
  newStart: number;
  newLines: number;
  lines: string[];
}

function patchBlock(s: Input | undefined): ToolContent | undefined {
  const path = str(s, "filePath");
  const hunks = s?.structuredPatch;
  if (path === undefined || !Array.isArray(hunks)) return undefined;
  if (hunks.length === 0) {
    if (s?.type === "create" && typeof s.content === "string")
      return diffBlock(path, "", s.content);
    return undefined;
  }
  let added = 0;
  let removed = 0;
  let unified = `--- a/${path}\n+++ b/${path}\n`;
  for (const h of hunks as Hunk[]) {
    unified += `@@ -${h.oldStart},${h.oldLines} +${h.newStart},${h.newLines} @@\n`;
    for (const line of h.lines) {
      if (line.startsWith("+")) added++;
      else if (line.startsWith("-")) removed++;
      unified += `${line}\n`;
    }
  }
  return { type: "diff", path, unified, added, removed, truncated: false };
}

/** A diff block replacing `oldText` with `newText` (line numbers start at 1: a snippet). */
export function diffBlock(path: string, oldText: string, newText: string): ToolContent {
  const oldLines = oldText === "" ? [] : oldText.replace(/\n$/, "").split("\n");
  const newLines = newText === "" ? [] : newText.replace(/\n$/, "").split("\n");
  let unified = `--- ${oldLines.length === 0 ? "/dev/null" : `a/${path}`}\n+++ b/${path}\n`;
  unified += `@@ -${oldLines.length === 0 ? 0 : 1},${oldLines.length} +1,${newLines.length} @@\n`;
  for (const l of oldLines) unified += `-${l}\n`;
  for (const l of newLines) unified += `+${l}\n`;
  return {
    type: "diff",
    path,
    unified,
    added: newLines.length,
    removed: oldLines.length,
    truncated: false,
  };
}
