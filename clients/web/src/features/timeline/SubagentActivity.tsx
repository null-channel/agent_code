import type { SessionView, SubagentRun } from "@agentcode/client";
import { isKnownItem, type Request } from "@agentcode/protocol";
import { useEffect, useMemo, useState } from "react";
import { Markdown, RelativeTime, Revealed, ScrollArea } from "../../common";
import type { Call } from "../../extensions/types";
import { ItemView } from "./ItemView";
import { CopyButton, ItemStatusText } from "./parts";
import { RequestRecord } from "./RequestRecord";
import { tree } from "./rows";
import { FullItemStore, ItemContext, ToggleStore } from "./state";
import { isActivityMarker, subagentInfo } from "./subagent-info";
import { Input, ToolBlock } from "./ToolCall";

interface Props {
  run: SubagentRun;
  view: SessionView;
  call: Call;
}

// Fetch only the selected thread. Keep live history following the same
// invocation and ignore late responses when switching tasks.
function useDetails({ run, view, call }: Props) {
  const { id, status } = run.item;
  const { thread } = subagentInfo(run.item);
  const [loaded, setLoaded] = useState<{ id: string; input: unknown }>();
  useEffect(() => {
    if (!thread) return;
    let closed = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    async function load() {
      try {
        const { item } = await call("session/item", { session_id: view.sessionId, item_id: id });
        if (closed) return;
        const input = item?.id === id && item.kind === "tool_call" ? item.input : undefined;
        setLoaded({ id, input });
        if (status === "in_progress" && input) timer = setTimeout(load, 15000);
      } catch {
        if (!closed) setLoaded({ id, input: undefined });
      }
    }
    void load();
    return () => {
      closed = true;
      clearTimeout(timer);
    };
  }, [id, thread, status, call, view.sessionId]);
  const current = loaded?.id === id ? loaded : undefined;
  return { info: subagentInfo(run.item, current?.input), loading: !!thread && !current };
}

export function SubagentActivity(props: Props) {
  const { run, view, call } = props;
  const { item, steps } = run;
  const { info, loading } = useDetails(props);
  const state = useMemo(
    () => ({
      toggles: new ToggleStore(),
      full: new FullItemStore(call, view.sessionId),
    }),
    [view.sessionId, call],
  );
  const requests = useMemo(() => {
    const map = new Map<string, Request[]>();
    for (const req of view.requests) {
      if (!req.item_id) continue;
      const list = map.get(req.item_id) ?? [];
      list.push(req);
      map.set(req.item_id, list);
    }
    return map;
  }, [view.requests]);
  const nodes = tree(steps, requests);
  const markers = new Set(
    nodes.filter(
      (n) =>
        isKnownItem(n.item) &&
        n.item.kind === "tool_call" &&
        isActivityMarker(n.item.input) &&
        !n.requests.length &&
        !n.children.length,
    ),
  );
  const last = steps.at(-1);
  const result = info.result;
  const duplicate =
    result && steps.some((s) => isKnownItem(s) && s.kind === "agent_message" && s.text === result);
  const parent =
    !info.prompt &&
    view.turns
      .find((t) => t.turn.id === item.turn_id)
      ?.items.find((i) => isKnownItem(i) && i.kind === "user_message");
  const parentText =
    parent && isKnownItem(parent) && parent.kind === "user_message"
      ? parent.content.flatMap((c) => (c.type === "text" && "text" in c ? [c.text] : [])).join("\n")
      : "";
  return (
    <ItemContext.Provider value={state}>
      <article
        key={item.id}
        className="min-w-0 space-y-4 rounded-lg border border-line bg-surface p-4 text-sm [overflow-wrap:anywhere]"
      >
        <header className="space-y-2">
          <div className="flex items-center justify-between gap-3">
            <h3 className="text-base font-semibold">
              <Revealed text={info.title} />
            </h3>
            <ItemStatusText status={item.status} />
          </div>
          <p className="text-xs text-muted">
            {run.turn ? `Turn ${run.turn.index + 1}` : "Earlier turn"} · Latest activity{" "}
            <RelativeTime
              ts={item.completed_at ?? last?.completed_at ?? last?.created_at ?? item.created_at}
            />
          </p>
          <dl className="flex flex-wrap gap-x-6 gap-y-2 border-y border-line py-3">
            <Field label="Agent" value={info.nickname ?? info.agent ?? "Not reported"} />
            {info.role && <Field label="Role" value={info.role} />}
            {view.session && <Field label="Session agent" value={view.session.agent_id} />}
            <Field label="Model" value={info.model ?? "Not reported"} />
            {info.effort && <Field label="Reasoning effort" value={info.effort} />}
          </dl>
        </header>
        {info.description && info.description !== info.title && (
          <Revealed text={info.description} />
        )}
        {info.prompt ? (
          <Prompt title="Prompt" text={info.prompt} />
        ) : (
          <>
            <p className="text-xs text-muted">
              {loading
                ? "Loading task details…"
                : info.encrypted
                  ? "The original subagent prompt is encrypted in the saved history."
                  : "No subagent prompt is available in this history."}
            </p>
            {parentText && <Prompt title="Parent request" text={parentText} />}
          </>
        )}
        {info.updates.length > 0 && (
          <section className="space-y-2">
            <h4 className="font-semibold">Progress</h4>
            {info.updates.map((message, index) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: reports are append-only.
              <div key={index} className="border-l-2 border-accent/60 pl-3">
                <Markdown text={message} />
              </div>
            ))}
          </section>
        )}
        {result && !duplicate && (
          <section className="space-y-2">
            <h4 className="font-semibold">Result</h4>
            <Markdown text={result} />
          </section>
        )}
        {requests.get(item.id)?.map((req) => (
          <RequestRecord key={req.id} request={req} />
        ))}
        {item.content.map((block, index) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: blocks have no ids.
          <ToolBlock key={index} block={block} />
        ))}
        {nodes
          .filter((n) => !markers.has(n))
          .map((node) => (
            <ItemView key={node.item.id} node={node} />
          ))}
        {(item.input != null || markers.size > 0 || item.locations.length > 0) && (
          <details className="text-xs">
            <summary className="cursor-pointer text-muted hover:text-fg">Technical details</summary>
            <div className="mt-2 space-y-2">
              {item.locations.map((l, index) => (
                // biome-ignore lint/suspicious/noArrayIndexKey: locations have no ids.
                <div key={index}>
                  <Revealed text={l.path} />
                  {l.line != null && `:${l.line}`}
                </div>
              ))}
              <Input input={item.input} />
              {[...markers].map((node) => (
                <ItemView key={node.item.id} node={node} />
              ))}
            </div>
          </details>
        )}
      </article>
    </ItemContext.Provider>
  );
}

function Field({ label, value }: { label: string; value: string }) {
  return (
    <div className="min-w-0">
      <dt className="text-xs text-muted">{label}</dt>
      <dd className="mt-0.5 font-medium">
        <Revealed text={value} />
      </dd>
    </div>
  );
}

function Prompt({ title, text }: { title: string; text: string }) {
  return (
    <section>
      <div className="flex items-center justify-between">
        <h4 className="font-semibold">{title}</h4>
        <CopyButton text={text} label={`Copy ${title.toLowerCase()}`} />
      </div>
      <ScrollArea
        label={title}
        className="mt-1 max-h-72 overflow-auto rounded-md bg-raised p-3 whitespace-pre-wrap"
      >
        <Revealed text={text} />
      </ScrollArea>
    </section>
  );
}
