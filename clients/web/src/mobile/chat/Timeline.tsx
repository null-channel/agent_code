import type { AnyItem, ContentBlock, Request, ToolContent, Turn } from "@agentcode/protocol";
import { isKnownItem, isKnownRequest } from "@agentcode/protocol";
import { memo } from "react";
import { Icon, toolKindIcon } from "../../common/icons/icons";
import { Markdown } from "../../common/markdown/Markdown";
import { itemStatusLabel } from "../../features/timeline/parts";
import { type ItemNode, type Row, sameNode } from "../../features/timeline/rows";

const dateTime = new Intl.DateTimeFormat(undefined, {
  month: "short",
  day: "numeric",
  hour: "numeric",
  minute: "2-digit",
});

export const TimelineRow = memo(function TimelineRow({
  row,
  toggleUndone,
}: {
  readonly row: Row;
  readonly toggleUndone: (id: Turn["id"]) => void;
}) {
  switch (row.type) {
    case "empty":
      return null;
    case "orphans":
      return <p className="mchat-turn-label">Earlier activity</p>;
    case "turn": {
      const ts = new Date(row.turn.started_at);
      const date = Number.isFinite(ts.getTime()) ? dateTime.format(ts) : row.turn.started_at;
      return (
        <div className="mchat-turn-label">
          <time dateTime={row.turn.started_at}>{date}</time>
          {row.turn.rewound_at ? (
            <button
              type="button"
              className="mchat-button mchat-button-quiet"
              aria-expanded={row.open}
              onClick={() => toggleUndone(row.turn.id)}
            >
              {row.open ? "Hide reverted turn" : "Show reverted turn"}
            </button>
          ) : null}
        </div>
      );
    }
    case "turn-end":
      return <TurnEnd turn={row.turn} />;
    case "request":
      return <RequestRecord request={row.request} />;
    case "item":
      return <ItemView node={row.node} />;
  }
});

const ItemView = memo(
  function ItemView({ node }: { readonly node: ItemNode }) {
    const { item, children, requests } = node;
    const related = (
      <>
        {children.map((child) => (
          <ItemView key={child.item.id} node={child} />
        ))}
        {requests.map((request) => (
          <RequestRecord key={request.id} request={request} />
        ))}
      </>
    );
    if (isKnownItem(item) && item.kind === "tool_call") {
      return (
        <details className="mchat-details mchat-tool">
          <summary>
            <Icon name={toolKindIcon(item.tool.kind)} size={17} />
            <span className="mchat-tool-name">{item.tool.title || item.tool.name}</span>
            <span className="mchat-muted">{itemStatusLabel(item.status)}</span>
          </summary>
          <div className="mchat-tool-body">
            {item.locations.length > 0 ? (
              <ul className="mchat-tool-paths">
                {item.locations.map((location, index) => (
                  // biome-ignore lint/suspicious/noArrayIndexKey: Location arrays can contain repeated paths and have no IDs.
                  <li key={index}>
                    {location.path}
                    {location.line ? `:${location.line}` : ""}
                  </li>
                ))}
              </ul>
            ) : null}
            {item.content.map((entry, index) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: Tool content blocks have no IDs.
              <ToolBlock key={index} content={entry} />
            ))}
            {item.content.length === 0 && item.input !== undefined ? (
              <pre>
                {typeof item.input === "string" ? item.input : JSON.stringify(item.input, null, 2)}
              </pre>
            ) : null}
            {related}
          </div>
        </details>
      );
    }
    return (
      <>
        <ItemContent item={item} />
        {related}
      </>
    );
  },
  (before, after) => sameNode(before.node, after.node),
);

function ItemContent({ item }: { readonly item: AnyItem }) {
  if (!isKnownItem(item)) return <p className="mchat-muted">Unsupported activity · {item.kind}</p>;
  switch (item.kind) {
    case "user_message":
      return (
        <div className="mchat-message mchat-message-user">
          <p className="mchat-message-by">You</p>
          {item.content.map((block, index) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: Message content blocks have no IDs.
            <UserBlock key={index} block={block} />
          ))}
        </div>
      );
    case "agent_message":
      return (
        <div className="mchat-message mchat-message-agent">
          <p className="mchat-message-by">Agent</p>
          {item.status === "in_progress" ? (
            <p className="mchat-plain">{item.text || "Writing…"}</p>
          ) : (
            <Markdown text={item.text} />
          )}
        </div>
      );
    case "reasoning":
      return (
        <details className="mchat-details">
          <summary>
            <Icon name="think" size={17} />
            {item.summarized ? "Reasoning summary" : "Reasoning"}
            {item.status === "in_progress" ? <span className="mchat-muted">Thinking…</span> : null}
          </summary>
          <p className="mchat-plain">{item.text}</p>
        </details>
      );
    case "plan":
      return (
        <details className="mchat-details">
          <summary>
            Plan · {item.entries.filter((entry) => entry.status === "completed").length} of{" "}
            {item.entries.length} done
          </summary>
          <ul className="mchat-plan">
            {item.entries.map((entry, index) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: Plan steps have no IDs.
              <li key={index}>
                <span className="mchat-muted">{itemStatusLabel(entry.status)}</span>
                <span>{entry.text}</span>
              </li>
            ))}
          </ul>
        </details>
      );
    case "notice":
      return (
        <p className={`mchat-notice${item.level === "error" ? " mchat-error" : ""}`}>{item.text}</p>
      );
    default:
      return null;
  }
}

function UserBlock({ block }: { readonly block: ContentBlock }) {
  switch (block.type) {
    case "text":
      return <p className="mchat-plain">{block.text}</p>;
    case "selection":
      return (
        <>
          <p className="mchat-muted">{block.path}</p>
          <pre>{block.text}</pre>
        </>
      );
    case "image":
      return <p className="mchat-muted">Image attachment · {block.media_type}</p>;
    case "file":
    case "diagnostics":
      return <p className="mchat-muted">{block.path}</p>;
    default:
      return <p className="mchat-muted">Attachment</p>;
  }
}

function ToolBlock({ content }: { readonly content: ToolContent }) {
  let body: string;
  switch (content.type) {
    case "text":
      body = content.text;
      break;
    case "diff":
      body = `${content.path} · +${content.added} −${content.removed}\n${content.unified}`;
      break;
    case "terminal":
      body = [
        content.cwd,
        `$ ${content.command}`,
        content.output,
        content.exit_code === undefined ? undefined : `Exit ${content.exit_code}`,
      ]
        .filter((value) => value !== undefined && value !== "")
        .join("\n");
      break;
    default:
      return <p className="mchat-muted">Unsupported tool output</p>;
  }
  return (
    <>
      <pre>{body}</pre>
      {content.truncated ? <p className="mchat-muted">Output shortened by server.</p> : null}
    </>
  );
}

function RequestRecord({ request }: { readonly request: Request }) {
  if (request.status === "open") return null;
  const permission =
    isKnownRequest(request) && request.kind === "permission" ? request.permission : null;
  const resolution = request.resolution;
  const chosen =
    resolution?.type === "option"
      ? permission?.options.find((option) => option.id === resolution.option_id)?.label
      : undefined;
  const status =
    request.status !== "resolved"
      ? "Closed"
      : resolution?.type === "declined"
        ? "Declined"
        : chosen || "Answered";
  return (
    <p className="mchat-notice">
      {permission?.title || "Agent request"} · {status}
    </p>
  );
}

function TurnEnd({ turn }: { readonly turn: Turn }) {
  const label =
    turn.error ||
    (turn.status === "failed"
      ? "Turn failed."
      : turn.status === "interrupted"
        ? "Turn interrupted."
        : turn.stop_reason === "max_turns"
          ? "Turn limit reached."
          : turn.stop_reason === "refusal"
            ? "The agent declined to continue."
            : `Turn ended · ${turn.status}`);
  return <p className={`mchat-notice${turn.status === "failed" ? " mchat-error" : ""}`}>{label}</p>;
}
