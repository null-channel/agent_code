// One item by kind, with the items produced inside it nested below. Memoised on the item
// node: the view keeps an unchanged item's identity, so a delta re-renders its own item
// and nothing else. Text from the agent goes through the shared Markdown component or into
// text nodes; never into HTML, a URL or a style.

import type {
  AgentMessageItem,
  AnyItem,
  Item,
  NoticeItem,
  PlanItem,
  ReasoningItem,
} from "@agentcode/protocol";
import { isKnownItem } from "@agentcode/protocol";
import { memo } from "react";
import { cx, Icon, Markdown } from "../../common";
import { own } from "../../common/lookup";
import { Chevron, CopyButton } from "./parts";
import { RequestRecord } from "./RequestRecord";
import type { ItemNode } from "./rows";
import { sameNode } from "./rows";
import { renderProbe, useToggle } from "./state";
import { ToolCall } from "./ToolCall";
import { UserMessage } from "./UserMessage";

export const ItemView = memo(
  function ItemView({ node }: { readonly node: ItemNode }) {
    const { item } = node;
    renderProbe.listener?.(item.id);
    const tool = isKnownItem(item) && item.kind === "tool_call";
    return (
      <div
        className="min-w-0"
        data-item-id={item.id}
        data-item-kind={item.kind}
        data-item-status={item.status}
      >
        {isKnownItem(item) ? <KnownItem item={item} node={node} /> : <UnknownItem item={item} />}
        {/* A tool call places its own nested items and request records; any other item with
            children or requests (unusual, but allowed) shows them below itself. */}
        {tool ? null : (
          <>
            <Requests node={node} />
            <Children node={node} />
          </>
        )}
      </div>
    );
  },
  (a, b) => sameNode(a.node, b.node),
);

function KnownItem({ item, node }: { readonly item: Item; readonly node: ItemNode }) {
  switch (item.kind) {
    case "user_message":
      return <UserMessage item={item} />;
    case "agent_message":
      return <AgentMessage item={item} inProgress={item.status === "in_progress"} />;
    case "reasoning":
      return <Reasoning id={item.id} item={item} inProgress={item.status === "in_progress"} />;
    case "tool_call":
      return (
        <ToolCall
          item={item}
          requests={<Requests node={node} />}
          nested={<Children node={node} />}
          childCount={node.children.length}
        />
      );
    case "plan":
      return <Plan item={item} />;
    case "notice":
      return <Notice item={item} />;
    default:
      return <UnknownItem item={item as AnyItem} />;
  }
}

/** Records of requests about this item. */
function Requests({ node }: { readonly node: ItemNode }) {
  if (node.requests.length === 0) return null;
  return (
    <div className="flex flex-col gap-1 px-3 py-1">
      {node.requests.map((r) => (
        <RequestRecord key={r.id} request={r} />
      ))}
    </div>
  );
}

/** Items produced inside this one (a subagent's steps). */
function Children({ node }: { readonly node: ItemNode }) {
  if (node.children.length === 0) return null;
  return (
    <ol className="mt-1 flex flex-col gap-2 border-l-2 border-line pl-3" aria-label="Steps inside">
      {node.children.map((c) => (
        <li key={c.item.id}>
          <ItemView node={c} />
        </li>
      ))}
    </ol>
  );
}

// Parsing a long, rich Markdown document on each frame can take longer than the
// frame itself. Keep all text visible while it grows, then format the whole item
// when it settles (including fenced code or links spanning multiple deltas).
const LIVE_MARKDOWN_LIMIT = 4096;

function StreamingMarkdown({
  text,
  inProgress,
  className = "",
}: {
  readonly text: string;
  readonly inProgress: boolean;
  readonly className?: string;
}) {
  if (inProgress && text.length > LIVE_MARKDOWN_LIMIT) {
    return <p className={cx("min-w-0 break-words whitespace-pre-wrap", className)}>{text}</p>;
  }
  return <Markdown text={text} className={className} />;
}

function AgentMessage({
  item,
  inProgress,
}: {
  readonly item: AgentMessageItem;
  readonly inProgress: boolean;
}) {
  return (
    <div className="group relative" data-agent-message="">
      <StreamingMarkdown
        text={item.text}
        inProgress={inProgress}
        className="text-sm leading-relaxed"
      />
      {inProgress ? <span className="text-xs text-muted">Writing…</span> : null}
      {item.text !== "" ? (
        <CopyButton
          text={item.text}
          label="Copy message"
          className="absolute -top-1 right-0 opacity-0 group-hover:opacity-100 focus:opacity-100"
        />
      ) : null}
    </div>
  );
}

function Reasoning({
  id,
  item,
  inProgress,
}: {
  readonly id: string;
  readonly item: ReasoningItem;
  readonly inProgress: boolean;
}) {
  const [open, setOpen] = useToggle(`reasoning:${id}`, false);
  const label = item.summarized ? "Reasoning summary" : "Reasoning";
  return (
    <div className="text-xs text-muted" data-reasoning="">
      <button
        type="button"
        className="inline-flex items-center gap-1 hover:text-fg"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        <Chevron open={open} />
        <Icon name="think" size={14} />
        {inProgress ? `${label} (thinking…)` : label}
      </button>
      {open ? (
        <div className="mt-1 border-l-2 border-line pl-3 italic">
          <StreamingMarkdown text={item.text} inProgress={inProgress} />
        </div>
      ) : null}
    </div>
  );
}

const PLAN_MARK: Readonly<Record<string, string>> = {
  completed: "Done",
  in_progress: "In progress",
  pending: "To do",
};

function Plan({ item }: { readonly item: PlanItem }) {
  const done = item.entries.filter((e) => e.status === "completed").length;
  return (
    <section
      className="rounded-md border border-line bg-surface px-3 py-2 text-sm"
      aria-label="Plan"
    >
      <p className="mb-1 text-xs text-muted">
        Plan: {done} of {item.entries.length} done
      </p>
      <ul className="flex flex-col gap-0.5">
        {item.entries.map((e, i) => (
          <li
            // biome-ignore lint/suspicious/noArrayIndexKey: plan entries have no ids; the plan is replaced whole.
            key={i}
            className="flex items-start gap-2"
            data-plan-status={e.status}
          >
            <PlanMark status={e.status} />
            <span
              className={cx(
                "min-w-0 flex-1",
                e.status === "completed" && "text-muted line-through",
              )}
            >
              {e.text}
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}

function PlanMark({ status }: { readonly status: string }) {
  const label = own(PLAN_MARK, status) ?? status;
  const box =
    status === "completed"
      ? "border-ok bg-ok text-white"
      : status === "in_progress"
        ? "border-accent text-accent"
        : "border-line text-muted";
  return (
    <span
      role="img"
      aria-label={label}
      title={label}
      className={cx(
        "mt-0.5 inline-flex h-4 w-4 shrink-0 items-center justify-center rounded border",
        box,
      )}
    >
      {status === "completed" ? <Icon name="check" size={12} /> : null}
      {status === "in_progress" ? <span className="h-1.5 w-1.5 rounded-full bg-accent" /> : null}
    </span>
  );
}

const NOTICE_CLASS: Readonly<Record<string, string>> = {
  info: "text-muted",
  warning: "text-warn",
  error: "text-danger",
};

function Notice({ item }: { readonly item: NoticeItem }) {
  const loud = item.level === "warning" || item.level === "error";
  return (
    <p
      className={cx(
        "flex items-start gap-1.5 text-xs",
        own(NOTICE_CLASS, item.level) ?? "text-muted",
      )}
      data-notice-code={item.code}
      data-notice-level={item.level}
    >
      {loud ? <Icon name="alert" size={14} className="mt-px shrink-0" /> : null}
      <span className="min-w-0 whitespace-pre-wrap">{item.text}</span>
    </p>
  );
}

/** A kind this version does not know: one neutral line that says which. */
function UnknownItem({ item }: { readonly item: AnyItem }) {
  return (
    <p
      className="rounded border border-dashed border-line px-2 py-1 text-xs text-muted"
      data-unknown-item=""
    >
      Unsupported item: {String(item.kind)}
    </p>
  );
}
