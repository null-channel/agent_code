// A tool call, rendered from its kind (never its name): a compact line with the kind's icon,
// the call's title and its status, which opens to the input, the locations it touches and
// what it shows (text, terminal output, diffs). Items produced inside it (a subagent's
// steps) and records of requests about it sit below.

import type { Item, ToolContent, UnknownVariant } from "@agentcode/protocol";
import { isKnownToolContent } from "@agentcode/protocol";
import type { ReactNode } from "react";
import { CodeBlock, cx, Revealed, ScrollArea, ToolKindIcon, toolKindLabel } from "../../common";
import { Chevron, CopyButton, ItemStatusText, Shortened } from "./parts";
import { useToggle } from "./state";

type ToolCall = Extract<Item, { kind: "tool_call" }>;

/** Kinds whose content is the point of the call: open from the start. */
const OPEN_BY_DEFAULT = new Set(["subagent"]);

/** Whether a tool call of this kind starts open. */
export function toolOpenByDefault(kind: string): boolean {
  return OPEN_BY_DEFAULT.has(kind);
}

/** Input longer than this is cut for display (the agent's input is unbounded). */
const INPUT_LIMIT = 20_000;

export function ToolCall({
  item,
  requests,
  nested,
  childCount,
}: {
  readonly item: ToolCall;
  /** Records of requests about this call; shown whether or not it is open. */
  readonly requests: ReactNode;
  /** Items produced inside this call. */
  readonly nested: ReactNode;
  readonly childCount: number;
}) {
  const kind = item.tool.kind;
  const [open, setOpen] = useToggle(`tool:${item.id}`, OPEN_BY_DEFAULT.has(kind));
  const title = item.tool.title ?? item.tool.name;
  return (
    <div
      className="rounded-md border border-line bg-surface text-sm"
      data-tool-call=""
      data-tool-kind-of={kind}
    >
      <button
        type="button"
        className="flex w-full min-w-0 items-center gap-2 px-3 py-1.5 text-left hover:bg-raised"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        <Chevron open={open} />
        <ToolKindIcon kind={kind} className="shrink-0 text-muted" />
        <span className="shrink-0 text-xs text-muted">{toolKindLabel(kind)}</span>
        <span className="min-w-0 flex-1 truncate">
          <Revealed text={title} />
        </span>
        <Summary item={item} childCount={childCount} />
        <ItemStatusText status={item.status} />
      </button>
      {requests}
      {open ? (
        <div className="flex flex-col gap-2 border-t border-line px-3 py-2">
          {item.locations.length > 0 ? (
            <ul className="flex flex-wrap gap-x-3 gap-y-0.5 font-mono text-xs text-muted">
              {item.locations.map((l, i) => (
                // biome-ignore lint/suspicious/noArrayIndexKey: locations have no ids.
                <li key={i}>
                  {l.path}
                  {l.line !== undefined && l.line !== null ? `:${l.line}` : ""}
                </li>
              ))}
            </ul>
          ) : null}
          <Input input={item.input} />
          {item.content.map((c, i) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: content blocks have no ids; deltas append to the last one.
            <ToolBlock key={i} block={c} />
          ))}
          {item.content.length === 0 && item.input === undefined && childCount === 0 ? (
            <p className="text-xs text-muted">Nothing to show yet.</p>
          ) : null}
          {nested}
        </div>
      ) : null}
    </div>
  );
}

/** Counts that fit on the compact line: lines changed, an exit code, steps inside. */
function Summary({ item, childCount }: { readonly item: ToolCall; readonly childCount: number }) {
  let added = 0;
  let removed = 0;
  let diffs = 0;
  let exit: number | undefined;
  for (const c of item.content) {
    if (!isKnownToolContent(c)) continue;
    if (c.type === "diff") {
      diffs += 1;
      added += c.added;
      removed += c.removed;
    } else if (c.type === "terminal" && typeof c.exit_code === "number") {
      exit = c.exit_code;
    }
  }
  return (
    <>
      {diffs > 0 ? (
        <span className="shrink-0 font-mono text-xs" data-diff-summary="">
          <span className="text-ok">+{added}</span> <span className="text-danger">-{removed}</span>
        </span>
      ) : null}
      {exit !== undefined ? (
        <span
          className={cx("shrink-0 font-mono text-xs", exit === 0 ? "text-muted" : "text-danger")}
        >
          exit {exit}
        </span>
      ) : null}
      {childCount > 0 ? (
        <span className="shrink-0 text-xs text-muted">
          {childCount} {childCount === 1 ? "step" : "steps"}
        </span>
      ) : null}
    </>
  );
}

/** The input as the agent gave it, as JSON. */
function Input({ input }: { readonly input: unknown }) {
  if (input === undefined || input === null) return null;
  let text: string;
  try {
    text = typeof input === "string" ? input : (JSON.stringify(input, null, 2) ?? String(input));
  } catch {
    text = String(input);
  }
  const cut = text.length > INPUT_LIMIT;
  return (
    <details className="text-xs" data-tool-input="">
      <summary className="cursor-pointer text-muted hover:text-fg">Input</summary>
      <CodeBlock
        code={cut ? `${text.slice(0, INPUT_LIMIT)}\n…` : text}
        {...(typeof input === "string" ? {} : { language: "json" })}
        className="mt-1"
      />
      {cut ? <p className="mt-1 text-warn">Shown in part: the input is long.</p> : null}
    </details>
  );
}

export function ToolBlock({ block }: { readonly block: ToolContent | UnknownVariant<"type"> }) {
  if (!isKnownToolContent(block)) {
    return (
      <p className="text-xs text-muted" data-unknown-content="">
        Unsupported content: {String(block.type)}
      </p>
    );
  }
  switch (block.type) {
    case "text":
      return (
        <div data-tool-text="">
          <ScrollArea
            as="pre"
            label="Tool text"
            className="max-h-96 overflow-auto rounded-md bg-raised p-2 font-mono text-xs whitespace-pre-wrap"
          >
            {block.text}
          </ScrollArea>
          {block.truncated ? <Shortened what="text" /> : null}
        </div>
      );
    case "terminal":
      return (
        <div data-terminal="">
          <div className="flex items-center gap-2 font-mono text-xs">
            <span className="text-muted">$</span>
            <code className="min-w-0 flex-1 break-all whitespace-pre-wrap">
              <Revealed text={block.command} />
            </code>
            <CopyButton text={block.command} label="Copy command" />
          </div>
          {block.cwd !== undefined && block.cwd !== null ? (
            <p className="font-mono text-xs text-muted">in {block.cwd}</p>
          ) : null}
          <ScrollArea
            as="pre"
            label="Terminal output"
            className="mt-1 max-h-96 overflow-auto rounded-md bg-raised p-2 font-mono text-xs whitespace-pre-wrap"
            data-terminal-output=""
          >
            {block.output}
          </ScrollArea>
          {block.truncated ? <Shortened what="output" /> : null}
          {typeof block.exit_code === "number" ? (
            <p
              className={cx("mt-1 text-xs", block.exit_code === 0 ? "text-muted" : "text-danger")}
              data-exit-code={block.exit_code}
            >
              Exit code {block.exit_code}
            </p>
          ) : null}
        </div>
      );
    case "diff":
      return (
        <div data-diff="">
          <p className="flex items-center gap-2 font-mono text-xs">
            <span className="min-w-0 flex-1 truncate">{block.path}</span>
            <span className="text-ok">+{block.added}</span>
            <span className="text-danger">-{block.removed}</span>
          </p>
          <CodeBlock code={block.unified} language="diff" className="mt-1" />
          {block.truncated ? <Shortened what="diff" /> : null}
        </div>
      );
    default:
      return null;
  }
}
