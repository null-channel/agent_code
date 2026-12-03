// What a tool call will do, in full, as text a person reads before approving it: the command
// with every line, the file and the whole change, the full URL, an MCP tool's server and input,
// and for any other tool its name and complete input. Nothing is shortened here; multi-line
// values sit in fenced blocks (the fence is longer than any backtick run inside), and input
// fields this module does not name are listed as JSON, so no part of the input is left out.
//
// Titles are one line: `oneLine` shows line breaks and control characters visibly.

type Input = Record<string, unknown>;

/** The MCP server a call goes to, as the SDK reports it. */
export interface McpServerInfo {
  name: string;
  source: string;
}

type Field = readonly [key: string, label: string];

/** The input fields shown by name for each tool, in order. The rest are listed as JSON. */
const FIELDS: Record<string, readonly Field[]> = {
  Bash: [
    ["command", "Command"],
    ["run_in_background", "Run in the background"],
    ["timeout", "Timeout (ms)"],
    ["dangerouslyDisableSandbox", "Run outside the sandbox"],
    ["description", "Claude's description"],
  ],
  Write: [
    ["file_path", "File"],
    ["content", "Content"],
  ],
  Edit: [
    ["file_path", "File"],
    ["old_string", "Replace"],
    ["new_string", "With"],
    ["replace_all", "Replace every occurrence"],
  ],
  MultiEdit: [["file_path", "File"]],
  NotebookEdit: [
    ["notebook_path", "Notebook"],
    ["cell_id", "Cell"],
    ["edit_mode", "Edit mode"],
    ["cell_type", "Cell type"],
    ["new_source", "New source"],
  ],
  Read: [
    ["file_path", "File"],
    ["offset", "From line"],
    ["limit", "Lines"],
    ["pages", "Pages"],
  ],
  Glob: [
    ["pattern", "Pattern"],
    ["path", "In"],
  ],
  Grep: [
    ["pattern", "Pattern"],
    ["path", "In"],
    ["glob", "Files"],
  ],
  WebFetch: [
    ["url", "URL"],
    ["prompt", "Prompt for the page"],
    ["offset", "From character"],
  ],
  WebSearch: [
    ["query", "Query"],
    ["allowed_domains", "Only these domains"],
    ["blocked_domains", "Not these domains"],
  ],
  Agent: [
    ["description", "Task"],
    ["subagent_type", "Agent type"],
    ["prompt", "Prompt"],
  ],
  Task: [
    ["description", "Task"],
    ["subagent_type", "Agent type"],
    ["prompt", "Prompt"],
  ],
  ExitPlanMode: [
    ["plan", "Plan"],
    ["planFilePath", "Plan file"],
  ],
};

/** Fields always shown as a block, even when they are one short line. */
const BLOCK_FIELDS = new Set(["command", "content", "old_string", "new_string", "new_source"]);

/** The longest value shown on the label's line. */
const INLINE_MAX = 200;

/** The tool's server and name for an `mcp__server__tool` call. */
export function mcpParts(name: string, server?: McpServerInfo): { server: string; tool: string } {
  const rest = name.slice("mcp__".length);
  if (server !== undefined && rest.startsWith(`${server.name}__`)) {
    return { server: server.name, tool: rest.slice(server.name.length + 2) };
  }
  const [first, ...others] = rest.split("__");
  return others.length > 0
    ? { server: first ?? rest, tool: others.join("__") }
    : { server: rest, tool: rest };
}

/** Everything the call will do, as text. */
export function describeCall(name: string, input: Input, server?: McpServerInfo): string {
  const parts: string[] = [];
  // The tool and server names are untrusted text too (an MCP server's name comes from config).
  const hidden = invisibleCharacters({ name, server, input });
  if (hidden.length > 0) {
    parts.push(
      `Warning: the input contains invisible or control characters (${hidden.join(", ")}). ` +
        "What a screen shows may differ from what runs.",
    );
  }
  if (name.startsWith("mcp__")) {
    const { server: s, tool } = mcpParts(name, server);
    parts.push(value("MCP server", s, false));
    if (server !== undefined) parts.push(value("Server configured in", server.source, false));
    parts.push(value("Tool", tool, false));
    parts.push(`Input:\n${fence(json(input))}`);
    return parts.join("\n");
  }
  const fields = FIELDS[name];
  if (fields === undefined) {
    parts.push(value("Tool", name, false));
    parts.push(`Input:\n${fence(json(input))}`);
    return parts.join("\n");
  }
  parts.push(value("Tool", name, false));
  const shown = new Set<string>();
  for (const [key, label] of fields) {
    if (!(key in input) || input[key] === undefined) continue;
    shown.add(key);
    parts.push(value(label, input[key], BLOCK_FIELDS.has(key)));
  }
  if (name === "MultiEdit" && Array.isArray(input.edits)) {
    shown.add("edits");
    parts.push(...multiEdits(input.edits));
  }
  const rest = Object.fromEntries(Object.entries(input).filter(([k]) => !shown.has(k)));
  if (Object.keys(rest).length > 0) parts.push(`Other input:\n${fence(json(rest))}`);
  return parts.join("\n");
}

function multiEdits(edits: unknown[]): string[] {
  const out: string[] = [];
  edits.forEach((edit, i) => {
    out.push(`Edit ${i + 1} of ${edits.length}:`);
    if (typeof edit !== "object" || edit === null || Array.isArray(edit)) {
      out.push(fence(json(edit)));
      return;
    }
    const e = edit as Input;
    const { old_string: from, new_string: to, replace_all: all, ...rest } = e;
    if (from !== undefined) out.push(value("Replace", from, true));
    if (to !== undefined) out.push(value("With", to, true));
    if (all !== undefined) out.push(value("Replace every occurrence", all, false));
    if (Object.keys(rest).length > 0) out.push(`Other input:\n${fence(json(rest))}`);
  });
  return out;
}

/** `Label: value` on one line when it is short and plain, else the label and a fenced block. */
function value(label: string, v: unknown, block: boolean): string {
  const text = typeof v === "string" ? v : json(v);
  const plain = !hasControl(text) && text.length <= INLINE_MAX;
  if (!block && plain) return `${label}: ${text === "" ? '""' : text}`;
  const lines = text.split("\n").length;
  const count = lines > 1 ? ` (${lines} lines)` : "";
  return `${label}${count}:\n${fence(text)}`;
}

/** `text` in a fenced block whose fence no run of backticks inside can close. */
export function fence(text: string): string {
  const longest = Math.max(0, ...(text.match(/`+/g) ?? []).map((run) => run.length));
  const ticks = "`".repeat(Math.max(3, longest + 1));
  return `${ticks}\n${text}\n${ticks}`;
}

function json(v: unknown): string {
  return JSON.stringify(v, null, 2) ?? "null";
}

/**
 * Characters a screen may not show as they are: controls (but newline and tab), bidi marks,
 * zero-width and blank-looking characters, line and paragraph separators, and the tag and
 * variation-selector blocks that can carry text no one sees.
 */
function isInvisible(code: number): boolean {
  return (
    (code < 0x20 && code !== 0x0a && code !== 0x09) ||
    (code >= 0x7f && code <= 0x9f) ||
    code === 0xad ||
    code === 0x34f ||
    code === 0x61c ||
    code === 0x115f ||
    code === 0x1160 ||
    code === 0x17b4 ||
    code === 0x17b5 ||
    (code >= 0x180b && code <= 0x180f) ||
    (code >= 0x200b && code <= 0x200f) ||
    (code >= 0x2028 && code <= 0x202e) ||
    (code >= 0x2060 && code <= 0x206f) ||
    code === 0x3164 ||
    code === 0xfeff ||
    code === 0xffa0 ||
    (code >= 0xfff9 && code <= 0xfffb) ||
    (code >= 0xe0000 && code <= 0xe007f) ||
    (code >= 0xe0100 && code <= 0xe01ef)
  );
}

/** Each character of `text`, invisible ones passed through `show`. */
function mapInvisible(text: string, show: (c: string) => string): string {
  let out = "";
  for (const c of text) out += isInvisible(c.codePointAt(0) ?? 0) ? show(c) : c;
  return out;
}

function hasControl(text: string): boolean {
  for (const c of text) {
    const code = c.codePointAt(0) ?? 0;
    if (code < 0x20 || (code >= 0x7f && code <= 0x9f)) return true;
  }
  return false;
}

function invisibleCharacters(input: Input): string[] {
  const found = new Set<string>();
  const visit = (v: unknown): void => {
    if (typeof v === "string") {
      mapInvisible(v, (c) => {
        found.add(codePoint(c));
        return c;
      });
    } else if (Array.isArray(v)) {
      for (const x of v) visit(x);
    } else if (typeof v === "object" && v !== null) {
      for (const [k, x] of Object.entries(v)) {
        visit(k);
        visit(x);
      }
    }
  };
  visit(input);
  return [...found].sort();
}

function codePoint(c: string): string {
  return `U+${(c.codePointAt(0) ?? 0).toString(16).toUpperCase().padStart(4, "0")}`;
}

/**
 * `text` as one line: line breaks become `⏎`, tabs spaces, and other invisible characters their
 * code point in angle brackets. Longer than `max` characters, it ends in `…`. Returns whether it
 * was cut.
 */
export function oneLine(text: string, max: number): { text: string; cut: boolean } {
  const flat = text.replace(/\r\n|\r|\n/g, " ⏎ ").replace(/\t/g, " ");
  const shown = Array.from(mapInvisible(flat, (c) => `<${codePoint(c)}>`));
  if (shown.length <= max) return { text: shown.join(""), cut: false };
  return { text: `${shown.slice(0, max - 1).join("")}…`, cut: true };
}
