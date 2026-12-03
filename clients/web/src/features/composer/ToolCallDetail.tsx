// What a permission request is about, in full: the linked tool call's kind, name and title,
// the files it touches, each command it would run (every line), each diff it would make,
// and every field of its input as the agent gave it. Nothing is cut short or folded away:
// long blocks scroll, and their heading says how many lines there are. Hidden and control
// characters are marked (see `ExactText`). Rendering follows the tool's kind and the shape
// of its input, never the tool's name.

import type { AnyItem, ToolContent, UnknownVariant } from "@agentcode/protocol";
import { isKnownItem, isKnownToolContent } from "@agentcode/protocol";
import { ExactText, Revealed, ToolKindIcon, toolKindLabel } from "../../common";

/** Input fields shown first, when present: what a person most needs to check. */
const FIRST_FIELDS = ["command", "cmd", "url", "file_path", "path", "pattern", "query"];

/** One field of a tool's input, as text. */
export interface InputField {
  /** The field's name; empty for an input that is not an object. */
  readonly key: string;
  readonly text: string;
}

function asText(value: unknown): string {
  if (typeof value === "string") return value;
  try {
    return JSON.stringify(value, null, 2) ?? String(value);
  } catch {
    return String(value);
  }
}

/**
 * Every field of a tool's input, the important ones first: strings as they are (every line
 * of a command), anything else as indented JSON. An input that is not an object is one field.
 */
export function inputFields(input: unknown): InputField[] {
  if (input === undefined || input === null) return [];
  if (typeof input !== "object" || Array.isArray(input)) return [{ key: "", text: asText(input) }];
  const entries = Object.entries(input as Record<string, unknown>);
  const rank = (k: string) => {
    const i = FIRST_FIELDS.indexOf(k);
    return i === -1 ? FIRST_FIELDS.length : i;
  };
  return entries
    .map(([key, value], i) => ({ key, text: asText(value), i }))
    .sort((a, b) => rank(a.key) - rank(b.key) || a.i - b.i)
    .map(({ key, text }) => ({ key, text }));
}

/**
 * The host of an http(s) URL as the network sees it (punycode for a name in another script)
 * when that differs from how it is written; null otherwise.
 */
export function asciiHost(value: string): string | null {
  const text = value.trim();
  if (!/^https?:\/\//i.test(text)) return null;
  try {
    const host = new URL(text).hostname;
    const written = /^https?:\/\/([^/?#:]*)/i.exec(text)?.[1]?.replace(/^.*@/, "") ?? "";
    return host !== written.toLowerCase() ? host : null;
  } catch {
    return null;
  }
}

/** The tool call a request is about, in full. */
export function ToolCallDetail({
  item,
  linked = true,
  promptTitle,
}: {
  readonly item: AnyItem | undefined;
  /** Whether the request names an item at all. */
  readonly linked?: boolean;
  readonly promptTitle: string;
}) {
  if (item === undefined && !linked) {
    return (
      <p className="text-xs text-warn" data-testid="request-tool-missing">
        This request names no tool call, so only the request's own text above says what it is for.
      </p>
    );
  }
  if (item === undefined) {
    return (
      <p className="text-xs text-warn" data-testid="request-tool-missing">
        The tool call this request is about has not reached this page, so only the request's own
        text above can be shown.
      </p>
    );
  }
  if (!isKnownItem(item) || item.kind !== "tool_call") {
    // A request linked to something other than a tool call: nothing more can be shown, and
    // the person must know that only the request's own text is there.
    return (
      <p className="text-xs text-warn" data-testid="request-tool-missing">
        This request is not linked to a tool call, so only the request's own text above can be
        shown.
      </p>
    );
  }
  const tool = item.tool;
  const commands = new Set<string>();
  for (const c of item.content) {
    if (isKnownToolContent(c) && c.type === "terminal") commands.add(c.command);
  }
  // A field holding exactly a command shown above is not shown twice.
  const fields = inputFields(item.input).filter((f) => !(f.key !== "" && commands.has(f.text)));
  const title = tool.title !== undefined && tool.title !== promptTitle ? tool.title : null;
  const nothing = item.content.length === 0 && fields.length === 0;
  return (
    <div
      className="flex min-w-0 flex-col gap-2 rounded-md border border-line bg-raised/50 p-2"
      data-testid="request-tool"
    >
      <p className="flex min-w-0 flex-wrap items-center gap-1.5 text-xs text-muted">
        <ToolKindIcon kind={tool.kind} size={14} />
        <span>{toolKindLabel(tool.kind)}</span>
        <span className="font-mono text-fg" data-tool-name="">
          <Revealed text={tool.name} exact />
        </span>
        {title !== null ? (
          <span className="min-w-0 break-words text-fg">
            · <Revealed text={title} exact />
          </span>
        ) : null}
      </p>
      {item.locations.length > 0 ? (
        <ul className="flex flex-col font-mono text-xs" aria-label="Files">
          {item.locations.map((l, i) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: locations have no ids.
            <li key={i} className="break-all">
              <Revealed text={l.path} exact />
              {typeof l.line === "number" ? `:${l.line}` : ""}
            </li>
          ))}
        </ul>
      ) : null}
      {item.content.map((c, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: content blocks have no ids.
        <ContentDetail key={i} block={c} />
      ))}
      {fields.length > 0 ? (
        <div className="flex flex-col gap-2" data-tool-input="">
          <p className="text-xs font-medium text-muted">Input, in full</p>
          {fields.map((f) => (
            <FieldDetail key={f.key} field={f} />
          ))}
        </div>
      ) : null}
      {nothing ? (
        <p className="text-xs text-warn">
          The agent has not said what the tool will be given; only the request's text above is
          known.
        </p>
      ) : null}
    </div>
  );
}

function FieldDetail({ field }: { readonly field: InputField }) {
  const host = asciiHost(field.text);
  return (
    <div className="flex flex-col gap-0.5" data-input-field={field.key}>
      {field.key !== "" ? (
        <p className="font-mono text-xs text-muted">
          <Revealed text={field.key} exact />
        </p>
      ) : null}
      <ExactText text={field.text} label={field.key === "" ? "Input" : `Input ${field.key}`} />
      {host !== null ? (
        <p className="text-xs text-warn" data-ascii-host="">
          Goes to the host <span className="font-mono">{host}</span>
        </p>
      ) : null}
    </div>
  );
}

function ContentDetail({ block }: { readonly block: ToolContent | UnknownVariant<"type"> }) {
  if (!isKnownToolContent(block)) {
    return (
      <p className="text-xs text-warn">
        The tool call holds content this version cannot show ({String(block.type)}).
      </p>
    );
  }
  const shortened = block.truncated ? (
    <p className="text-xs font-medium text-warn">
      The server shortened this, keeping the start and the end: the middle is not shown.
    </p>
  ) : null;
  switch (block.type) {
    case "terminal":
      return (
        <div className="flex flex-col gap-0.5" data-request-command="">
          <p className="text-xs font-medium text-muted">
            Command
            {typeof block.cwd === "string" && block.cwd !== "" ? (
              <>
                {" "}
                in{" "}
                <span className="font-mono text-fg">
                  <Revealed text={block.cwd} exact />
                </span>
              </>
            ) : null}
          </p>
          {/* `truncated` is about the output, which a request does not show. */}
          <ExactText text={block.command} label="Command" />
        </div>
      );
    case "diff":
      return (
        <div className="flex flex-col gap-0.5" data-request-diff="">
          <p className="flex flex-wrap items-center gap-2 text-xs">
            <span className="font-medium text-muted">Changes</span>
            <span className="min-w-0 font-mono break-all">
              <Revealed text={block.path} exact />
            </span>
            <span className="font-mono text-ok">+{block.added}</span>
            <span className="font-mono text-danger">-{block.removed}</span>
          </p>
          <ExactText text={block.unified} label={`Diff of ${block.path}`} diff />
          {shortened}
        </div>
      );
    case "text":
      return block.text === "" ? null : (
        <div className="flex flex-col gap-0.5">
          <ExactText text={block.text} label="Text" />
          {shortened}
        </div>
      );
    default:
      return null;
  }
}
