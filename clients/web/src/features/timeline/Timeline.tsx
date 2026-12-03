// PLACEHOLDER timeline, to be replaced by work package A6. A plain list of every held item
// by turn: enough to use the app end to end and to show how a feature reads the session
// view. A6 owns this directory and replaces it with item rendering by kind, streaming and
// virtualisation (see `VirtualList` in common).

import type { AnyItem, ContentBlock, Item, ToolContent, UnknownVariant } from "@agentcode/protocol";
import { isKnownContentBlock, isKnownItem, isKnownToolContent } from "@agentcode/protocol";
import { useState } from "react";
import { CodeBlock } from "../../common/code/CodeBlock";
import { Button } from "../../common/components/Button";
import { ToolKindIcon, toolKindLabel } from "../../common/icons/icons";
import { Markdown } from "../../common/markdown/Markdown";
import type { SessionFeatureProps } from "../../extensions/types";

export function Timeline({ view, client, session }: SessionFeatureProps) {
  const [loading, setLoading] = useState(false);
  const empty = view.turns.length === 0 && view.orphans.length === 0;
  return (
    <div className="mx-auto flex max-w-3xl flex-col gap-4 px-4 py-4" data-testid="timeline">
      {view.hasOlder ? (
        <Button
          size="sm"
          variant="ghost"
          disabled={loading}
          onClick={() => {
            setLoading(true);
            client.loadOlder(session.id).finally(() => setLoading(false));
          }}
        >
          {loading ? "Loading…" : "Load earlier"}
        </Button>
      ) : null}
      {empty ? <p className="text-sm text-muted">No turns yet. Send a prompt to start.</p> : null}
      {view.orphans.map((g) => (
        <ol key={g.turnId} className="flex flex-col gap-3">
          {g.items.map((item) => (
            <ItemRow key={item.id} item={item} />
          ))}
        </ol>
      ))}
      {view.turns.map(({ turn, items }) => (
        <section
          key={turn.id}
          aria-label={`Turn ${turn.index + 1}`}
          data-turn-status={turn.status}
          className={turn.rewound_at ? "opacity-50" : undefined}
        >
          {turn.rewound_at ? <p className="mb-1 text-xs text-muted">Undone</p> : null}
          <ol className="flex flex-col gap-3">
            {items.map((item) => (
              <ItemRow key={item.id} item={item} />
            ))}
          </ol>
          {turn.status === "failed" || turn.status === "interrupted" ? (
            <p className="mt-2 text-xs text-danger">Turn {turn.status}</p>
          ) : null}
        </section>
      ))}
    </div>
  );
}

function ItemRow({ item }: { item: AnyItem }) {
  return (
    <li className="min-w-0" data-item-kind={item.kind} data-item-status={item.status}>
      {isKnownItem(item) ? (
        <KnownItem item={item} />
      ) : (
        <p className="rounded border border-dashed border-line px-2 py-1 text-xs text-muted">
          Unsupported item ({item.kind})
        </p>
      )}
    </li>
  );
}

function KnownItem({ item }: { item: Item }) {
  switch (item.kind) {
    case "user_message":
      return (
        <div className="ml-auto max-w-[85%] rounded-lg bg-raised px-3 py-2 text-sm">
          {item.content.map((b, i) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: content blocks have no ids.
            <UserBlock key={i} block={b} />
          ))}
        </div>
      );
    case "agent_message":
      return <Markdown text={item.text} className="text-sm" />;
    case "reasoning":
      return (
        <p className="border-l-2 border-line pl-3 text-xs whitespace-pre-wrap text-muted italic">
          {item.text}
        </p>
      );
    case "tool_call":
      return (
        <div className="rounded-md border border-line bg-surface px-3 py-2 text-sm">
          <p className="flex items-center gap-2">
            <ToolKindIcon kind={item.tool.kind} />
            <span className="font-medium">{toolKindLabel(item.tool.kind)}</span>
            <span className="min-w-0 flex-1 truncate">{item.tool.title ?? item.tool.name}</span>
            <span className="text-xs text-muted">{item.status}</span>
          </p>
          {item.content.map((c, i) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: content blocks have no ids.
            <ToolBlock key={i} block={c} />
          ))}
        </div>
      );
    case "plan":
      return (
        <ul className="rounded-md border border-line px-3 py-2 text-sm">
          {item.entries.map((e, i) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: plan entries have no ids.
            <li key={i} data-plan-status={e.status}>
              [{e.status === "completed" ? "x" : e.status === "in_progress" ? "~" : " "}] {e.text}
            </li>
          ))}
        </ul>
      );
    case "notice":
      return (
        <p
          className={
            item.level === "error"
              ? "text-xs text-danger"
              : item.level === "warning"
                ? "text-xs text-warn"
                : "text-xs text-muted"
          }
        >
          {item.text}
        </p>
      );
    default:
      return null;
  }
}

function UserBlock({ block }: { block: ContentBlock | UnknownVariant<"type"> }) {
  if (!isKnownContentBlock(block)) return <p className="text-muted">[{block.type}]</p>;
  switch (block.type) {
    case "text":
      return <p className="whitespace-pre-wrap">{block.text}</p>;
    case "file":
      return <p className="font-mono text-xs">File: {block.path}</p>;
    case "selection":
      return <CodeBlock code={block.text} noCopy />;
    case "image":
      return <p className="text-xs text-muted">[Image, {block.media_type}]</p>;
    case "diagnostics":
      return <p className="font-mono text-xs">Diagnostics: {block.path}</p>;
    default:
      return null;
  }
}

function ToolBlock({ block }: { block: ToolContent | UnknownVariant<"type"> }) {
  if (!isKnownToolContent(block)) return null;
  switch (block.type) {
    case "text":
      return <p className="mt-1 text-xs whitespace-pre-wrap">{block.text}</p>;
    case "diff":
      return (
        <div className="mt-2">
          <p className="font-mono text-xs">
            {block.path} +{block.added} -{block.removed}
          </p>
          <CodeBlock code={block.unified} language="diff" />
        </div>
      );
    case "terminal":
      return (
        <div className="mt-2">
          <p className="font-mono text-xs">$ {block.command}</p>
          <CodeBlock code={block.output} noCopy />
          {block.exit_code !== undefined && block.exit_code !== null ? (
            <p className="text-xs text-muted">exit {block.exit_code}</p>
          ) : null}
        </div>
      );
    default:
      return null;
  }
}
