// Small pieces that show a project's trust in place: the one-line banner on its sessions and
// in the new-session dialog, the sidebar marker, an agent's origin badge, the notice for a
// call the server refused because the project is not trusted, and revoking trust.

import type { AgentOrigin, Project } from "@agentcode/protocol";
import { useState } from "react";
import { Button } from "../components/Button";
import { cx } from "../components/cx";
import { Dialog } from "../components/Dialog";
import { useConnectionInfo, useServerView } from "../hooks/app";
import { hasScope } from "../hooks/capabilities";
import { Icon } from "../icons/icons";
import { Revealed } from "../text/Revealed";
import { Exact } from "./ConfigPreview";
import { type TrustLoss, useTrust } from "./context";
import { NoAdmin } from "./TrustDialog";
import { errorMessage, isForbidden, needsTrust, newIdempotencyKey, originLabel } from "./trust";

/** The project with this id from the server feed. */
export function useProject(projectId: string | null | undefined): Project | undefined {
  const view = useServerView();
  return projectId == null ? undefined : view.projects.find((p) => p.id === projectId);
}

const LOST_TEXT: Readonly<Record<TrustLoss, string>> = {
  here: "Trust in this project was revoked. Its own configuration is no longer loaded.",
  revoked:
    "Trust in this project was revoked elsewhere while this page was open. Its own configuration is no longer loaded.",
  suspended:
    "The server withdrew trust in this project because a turn changed the project's own configuration (.agentcode/). It is no longer loaded; review what it contains now before trusting it again.",
  suspended_unchecked:
    "The server withdrew trust in this project because a turn was cut off before the server could check whether it changed the project's own configuration (.agentcode/). It is no longer loaded; review it before trusting it again.",
  elsewhere:
    "This project stopped being trusted while this page was open (revoked elsewhere, or withdrawn by the server). Its configuration is no longer loaded.",
};

/** The sentence for a project that stopped being trusted while the page was open. */
export function lostText(how: TrustLoss): string {
  return LOST_TEXT[how];
}

/** The label of the button that opens the trust dialog, after a loss of this kind. */
export function reviewLabel(how: TrustLoss | undefined): string {
  return how === "suspended" ? "See what it contains now…" : "Review and trust…";
}

/**
 * One line over a project's sessions and in the new-session dialog: the project has its own
 * configuration that is not loaded, with a button that opens the trust dialog. Says so in
 * place when trust was lost while the page was open. Renders nothing otherwise.
 */
export function TrustBanner({
  projectId,
  className,
}: {
  readonly projectId: string | null | undefined;
  readonly className?: string;
}) {
  const project = useProject(projectId);
  const { openTrust, lost } = useTrust();
  if (project === undefined || project.trusted === true) return null;
  const how = lost.get(project.id);
  if (how === undefined && !needsTrust(project)) return null;
  return (
    <div
      role={how !== undefined ? "alert" : "status"}
      className={cx(
        "flex flex-wrap items-center gap-x-2 gap-y-1 border-b px-4 py-1.5 text-xs",
        how !== undefined && how !== "here" ? "border-warn bg-warn/15" : "border-line bg-raised",
        className,
      )}
      data-testid="trust-banner"
      data-trust-lost={how}
    >
      <Icon
        name="shield"
        size={14}
        className={how !== undefined && how !== "here" ? "text-warn" : "text-muted"}
      />
      <span className="min-w-0 flex-1">
        {how !== undefined
          ? lostText(how)
          : "This project has its own configuration (.agentcode/), which is not loaded until you trust the project."}
      </span>
      {needsTrust(project) ? (
        <Button size="sm" onClick={() => openTrust(project.id)}>
          {reviewLabel(how)}
        </Button>
      ) : null}
    </div>
  );
}

/** The quiet sidebar marker on a project whose own configuration is not loaded. */
export function TrustMarker({ project }: { readonly project: Project | null }) {
  const { openTrust, lost } = useTrust();
  if (project === null || !needsTrust(project)) return null;
  const was = lost.has(project.id);
  return (
    <button
      type="button"
      onClick={() => openTrust(project.id)}
      title="This project has its own configuration that is not loaded. Review it."
      className={cx(
        "inline-flex shrink-0 items-center gap-0.5 rounded px-1 text-[10px] font-normal normal-case hover:bg-raised",
        was ? "text-warn" : "text-muted",
      )}
      data-testid="trust-marker"
    >
      <Icon name="shield" size={11} />
      {was ? "No longer trusted" : "Not trusted"}
    </button>
  );
}

/** Where an agent comes from, as a small badge. */
export function OriginBadge({ origin }: { readonly origin: AgentOrigin | undefined }) {
  return (
    <span
      className={cx(
        "inline-flex shrink-0 items-center gap-0.5 rounded px-1.5 text-[10px] font-medium",
        origin === "project" ? "bg-warn/15 text-warn" : "bg-raised text-muted",
      )}
      data-origin={origin ?? "unknown"}
    >
      {origin === "project" ? <Icon name="shield" size={10} /> : null}
      {originLabel(origin)}
    </span>
  );
}

/**
 * In place of a raw error: the server refused because the project is not trusted. Shows
 * what the server said and offers the trust dialog.
 */
export function TrustRefusal({
  project,
  what,
  message,
}: {
  readonly project: Project;
  /** What did not happen: "The session was not started". */
  readonly what: string;
  readonly message: string;
}) {
  const { openTrust } = useTrust();
  return (
    <div
      role="alert"
      className="flex flex-col gap-1.5 rounded-md border border-warn bg-warn/10 p-2 text-xs"
      data-testid="trust-refusal"
    >
      <p className="font-medium">
        {what}: the agent comes from this project's own configuration, and the project is not
        trusted.
      </p>
      <p className="text-muted break-words">
        The server said: <Revealed text={message} />
      </p>
      <div>
        <Button size="sm" icon="shield" onClick={() => openTrust(project.id)}>
          Review and trust…
        </Button>
      </div>
    </div>
  );
}

/** A button that revokes trust in a project, after asking. */
export function RevokeTrustButton({ project }: { readonly project: Project }) {
  const [asking, setAsking] = useState(false);
  return (
    <>
      <Button variant="secondary" onClick={() => setAsking(true)}>
        Revoke trust…
      </Button>
      {asking ? <RevokeTrustDialog project={project} onClose={() => setAsking(false)} /> : null}
    </>
  );
}

/** Asks before trust is withdrawn; Cancel, the safe answer, has the focus. */
export function RevokeTrustDialog({
  project,
  onClose,
}: {
  readonly project: Project;
  readonly onClose: () => void;
}) {
  const info = useConnectionInfo();
  const { revokingHere } = useTrust();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [forbidden, setForbidden] = useState(false);
  const [key] = useState(newIdempotencyKey);
  const admin = info !== null && hasScope(info.scopes, "admin") && !forbidden;

  const revoke = async () => {
    if (info === null) return;
    setBusy(true);
    setError(null);
    const undo = revokingHere(project.id);
    try {
      await info.call("project/trust", {
        project_id: project.id,
        trusted: false,
        idempotency_key: key,
      });
      onClose();
    } catch (err) {
      undo();
      if (isForbidden(err)) setForbidden(true);
      else setError(`Not revoked: ${errorMessage(err)}`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open
      onClose={onClose}
      title="Revoke trust"
      footer={
        <>
          <Button data-autofocus="" onClick={onClose}>
            Cancel
          </Button>
          {admin ? (
            <Button variant="danger" onClick={() => void revoke()} disabled={busy}>
              {busy ? "Revoking…" : "Revoke trust"}
            </Button>
          ) : null}
        </>
      }
    >
      <div className="flex flex-col gap-2 text-sm">
        <p>
          Stop loading the configuration of <Revealed exact breaks text={project.name} /> (
          <Exact text={project.root} />
          )?
        </p>
        <p className="text-muted">
          Its agents and MCP servers are no longer offered. Sessions running on one of its agents
          can finish a turn that is running and then cannot start another. You can trust it again
          after reviewing it.
        </p>
        {!admin && info !== null ? <NoAdmin root={project.root} action="untrust" /> : null}
        {error !== null ? (
          <p role="alert" className="text-danger">
            {error}
          </p>
        ) : null}
      </div>
    </Dialog>
  );
}
