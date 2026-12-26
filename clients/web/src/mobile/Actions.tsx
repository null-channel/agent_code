import type { ServerView } from "@agentcode/client";
import type { SessionId, SessionSummary } from "@agentcode/protocol";
import { useEffect, useRef } from "react";
import { Icon } from "../common/icons/icons";
import type { Active } from "./connection";
import { Review } from "./review/Review";
import { NewSession } from "./sessions/NewSession";
import { Workflows } from "./workflows/Workflows";

export type Panel =
  | "new"
  | "workflows"
  | "review"
  | {
      index: number;
      revision: string;
      ticket?: number;
      title: string;
    };

interface Props {
  panel: Panel;
  active: Active;
  view: ServerView;
  session: SessionSummary | undefined;
  show: (panel: Panel | null) => void;
  open: (id: SessionId) => void;
}

export function Actions({ panel, active, view, session, show, open }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const node = dialog.current;
    node?.showModal();
    return () => node?.close();
  }, []);
  const title =
    panel === "new"
      ? "New session"
      : panel === "workflows"
        ? "Workflows"
        : panel === "review"
          ? "Review changes"
          : panel.title;
  const close = () => show(null);
  const project = view.projects.find((p) => p.id === session?.project_id);
  return (
    <dialog className="mobile-actions" ref={dialog} onCancel={close} aria-labelledby="action-title">
      <header>
        <h2 id="action-title">{title}</h2>
        <button type="button" aria-label="Close" onClick={close}>
          <Icon name="close" size={22} />
        </button>
      </header>
      <div className="mobile-action-body">
        {panel === "new" ? (
          <NewSession
            active={active}
            view={view}
            onCreated={(id) => {
              close();
              open(id);
            }}
          />
        ) : !session ? (
          <p role="status">This session is no longer available.</p>
        ) : panel === "workflows" ? (
          <Workflows active={active} session={session} project={project} onFinish={show} />
        ) : (
          <Review
            active={active}
            session={session}
            project={project}
            {...(typeof panel === "object" ? { finish: panel } : {})}
            onDone={close}
          />
        )}
      </div>
    </dialog>
  );
}
