// While g is held, move a highlight only. Opening intermediate conversations
// would mark their results read and add every step to the browser history.
import type { SessionSummary } from "@agentcode/protocol";
import { type RefObject, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { cx } from "../../common/components/cx";
import { useApp, useServerView, useStore } from "../../common/hooks/app";
import { defineKeys, useKeys } from "../../common/hooks/keys";
import { useMediaQuery } from "../../common/hooks/media";
import { QUESTIONS } from "../../common/questions";
import { navigate, pathOf } from "../router";
import { SessionDot } from "../session/SessionDot";
import { useChatProjects } from "../sidebar/chat-projects";
import { attentionQueue, sidebarOrder, stepAttention, stepSession } from "./sessions";

const CYCLE_KEYS = defineKeys({
  section: "Sessions",
  keys: {
    gj: "Hold g and press j for the next session. Release g to open.",
    gk: "Hold g and press k for the previous session. Release g to open.",
    gh: "Hold g and press h for the previous session needing attention",
    gl: "Hold g and press l for the next session needing attention",
  },
});

interface Selection {
  readonly attention: boolean;
  readonly session: SessionSummary | null;
}

export function SessionCycle({
  openSessionId,
  lastAttention,
}: {
  readonly openSessionId: string | null;
  readonly lastAttention: RefObject<SessionSummary | null>;
}) {
  const { keys, serverSessions } = useApp();
  const view = useServerView();
  const { index: chats } = useChatProjects();
  const pending = useStore(serverSessions.reviews.pending);
  const compact = useMediaQuery("(max-height: 26rem)");
  const latest = useRef(view);
  latest.current = view;
  const [preview, setPreview] = useState<Selection | null>(null);
  useEffect(() => keys.held.cancel, [keys]);

  const list = (attention: boolean) => {
    const all = sidebarOrder(latest.current, chats);
    return attention ? attentionQueue(all, serverSessions.reviews.pending.getSnapshot()) : all;
  };

  const start = (first: string) => {
    // Keyup can arrive before React renders the last movement.
    let selected: Selection | null = null;
    return keys.held.start("g", first, {
      move(key) {
        if (key !== "j" && key !== "k" && key !== "h" && key !== "l") return;
        const attention = key === "h" || key === "l";
        const n = key === "j" || key === "l" ? 1 : -1;
        const from = selected?.session?.id ?? openSessionId;
        const order = list(attention);
        const session = attention
          ? stepAttention(order, from, lastAttention.current, n)
          : stepSession(order, from, n);
        selected = { attention, session };
        setPreview(selected);
      },
      finish(commit) {
        setPreview(null);
        if (!commit || !selected?.session) return;
        // Never silently substitute another row if the feed changed mid-gesture.
        const id = selected.session.id;
        const target = list(selected.attention).find((s) => s.id === id);
        if (!target) return keys.say("Session no longer in the list");
        if (selected.attention) lastAttention.current = target;
        if (target.id !== openSessionId) navigate(pathOf("s", target.id));
      },
    });
  };
  useKeys(CYCLE_KEYS, {
    keys: {
      gj: () => start("j"),
      gk: () => start("k"),
      gh: () => start("h"),
      gl: () => start("l"),
    },
  });

  if (!preview) return null;
  const all = sidebarOrder(view, chats);
  const rows = preview.attention ? attentionQueue(all, pending) : all;
  const at = rows.findIndex((s) => s.id === preview.session?.id);
  const size = compact ? 3 : 7;
  const first = Math.max(0, Math.min(at - Math.floor(size / 2), rows.length - size));
  const title = preview.attention ? "Needs attention" : "Sessions";
  return createPortal(
    <div className="pointer-events-none fixed inset-0 z-50 grid place-items-center bg-black/20 p-4">
      <section
        aria-label={title}
        className="max-h-full w-full max-w-md overflow-hidden rounded-xl border border-line bg-surface p-2 text-sm text-fg shadow-xl"
      >
        <header className="flex items-center justify-between px-2 pt-1 pb-2">
          <h2 className="font-semibold">{title}</h2>
          {at >= 0 && (
            <span className="text-xs text-muted tabular-nums">
              {at + 1} / {rows.length}
            </span>
          )}
        </header>
        <div aria-live="polite" aria-atomic="true" className="sr-only">
          {rows[at]?.title ?? (at >= 0 ? "Untitled session" : "")}
        </div>
        {at < 0 ? (
          <p role="status" className="p-2 text-muted">
            {preview.session
              ? "Session no longer in the list"
              : preview.attention
                ? "Nothing needs your attention"
                : "No sessions"}
          </p>
        ) : (
          <ol>
            {rows.slice(first, first + size).map((s, i) => {
              const active = i + first === at;
              return (
                <li
                  key={s.id}
                  aria-current={active || undefined}
                  className={cx(
                    "flex items-center gap-2 rounded-md px-2 py-2",
                    active && "bg-accent/10 ring-1 ring-inset ring-accent",
                  )}
                >
                  <SessionDot session={s} />
                  <span className="min-w-0 flex-1 truncate">{s.title ?? "Untitled session"}</span>
                  <span className="max-w-32 truncate text-xs text-muted">
                    {s.project_id === QUESTIONS
                      ? (chats.projects.find((p) => p.id === chats.assignments.get(s.id))?.name ??
                        "Chats")
                      : (view.projects.find((p) => p.id === s.project_id)?.name ??
                        "Other sessions")}
                  </span>
                </li>
              );
            })}
          </ol>
        )}
        <footer className="mt-2 flex flex-wrap justify-between gap-2 border-t border-line px-2 pt-2 pb-1 text-xs text-muted">
          <span>{preview.attention ? "h / l · Attention" : "j / k · Sessions"}</span>
          <span>Release g to open · Esc to cancel</span>
        </footer>
      </section>
    </div>,
    document.body,
  );
}
