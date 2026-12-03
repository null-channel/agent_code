// The trust dialog: what trusting a project would load (`project/config`), shown exactly,
// and a button to trust it. Opened only by the person (a marker, a banner, an error's
// button), never on its own.
//
// The confirm button is not the default action: nothing is focused on open, Enter submits
// nothing, and Cancel comes first. On confirm the preview is fetched again and compared
// with what was shown; if anything differs nothing is trusted and the new preview is shown
// instead. Only then is `project/trust` called, with an idempotency key. Without the admin
// scope the preview is still shown, with how to trust the project from the command line on
// the server's machine.

import type { ProjectConfigResult, ProjectId } from "@agentcode/protocol";
import { useEffect, useRef, useState } from "react";
import { Button } from "../components/Button";
import { Dialog } from "../components/Dialog";
import { useConnectionInfo, useServerView } from "../hooks/app";
import { hasScope } from "../hooks/capabilities";
import { Icon } from "../icons/icons";
import { Revealed } from "../text/Revealed";
import { ConfigPreview, Exact } from "./ConfigPreview";
import {
  cliCommand,
  errorMessage,
  isForbidden,
  isTrusted,
  newIdempotencyKey,
  samePreview,
} from "./trust";

type Busy = "checking" | "trusting" | null;

/**
 * How long the confirm button stays disabled after a changed configuration replaced the one
 * shown, so the second click of a double click (or a click made before the page changed)
 * cannot trust a configuration the person has not seen.
 */
export const CHANGED_HOLD_MS = 800;

export function TrustDialog({
  projectId,
  onClose,
}: {
  readonly projectId: ProjectId;
  readonly onClose: () => void;
}) {
  const info = useConnectionInfo();
  const view = useServerView();
  const project = view.projects.find((p) => p.id === projectId);
  const [preview, setPreview] = useState<ProjectConfigResult | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [busy, setBusy] = useState<Busy>(null);
  const [changed, setChanged] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [forbidden, setForbidden] = useState(false);
  const [done, setDone] = useState(false);
  const [holding, setHolding] = useState(false);
  const key = useRef<string | null>(null);
  const holdTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(
    () => () => {
      if (holdTimer.current !== null) clearTimeout(holdTimer.current);
    },
    [],
  );
  const call = info?.call;

  useEffect(() => {
    if (call === undefined) return;
    let live = true;
    setLoadError(null);
    call("project/config", { project_id: projectId }).then(
      (r) => {
        if (live) setPreview(r);
      },
      (err: unknown) => {
        if (live) setLoadError(errorMessage(err));
      },
    );
    return () => {
      live = false;
    };
  }, [call, projectId]);

  const admin = info !== null && hasScope(info.scopes, "admin") && !forbidden;
  const alreadyTrusted = !done && (isTrusted(project) || preview?.trusted === true);

  const confirm = async () => {
    if (call === undefined || preview === null || busy !== null || holding) return;
    const shown = preview;
    setBusy("checking");
    setError(null);
    setChanged(false);
    try {
      const again = await call("project/config", { project_id: projectId });
      if (!samePreview(shown, again)) {
        // Refused: the person has not seen this. Show it instead, with a new key.
        key.current = null;
        setPreview(again);
        setChanged(true);
        setHolding(true);
        if (holdTimer.current !== null) clearTimeout(holdTimer.current);
        holdTimer.current = setTimeout(() => setHolding(false), CHANGED_HOLD_MS);
        return;
      }
      setBusy("trusting");
      key.current ??= newIdempotencyKey();
      await call("project/trust", {
        project_id: projectId,
        trusted: true,
        idempotency_key: key.current,
      });
      setDone(true);
    } catch (err) {
      if (isForbidden(err)) setForbidden(true);
      else setError(`Not trusted: ${errorMessage(err)}`);
    } finally {
      setBusy(null);
    }
  };

  const canConfirm =
    admin &&
    preview !== null &&
    !done &&
    !alreadyTrusted &&
    busy === null &&
    !holding &&
    info !== null;

  return (
    <Dialog
      open
      onClose={onClose}
      title="Trust this project"
      description="Review what trusting it would load."
      wide
      footer={
        <>
          <Button onClick={onClose}>{done || alreadyTrusted ? "Close" : "Cancel"}</Button>
          {admin && !done && !alreadyTrusted ? (
            <Button
              icon="shield"
              onClick={() => void confirm()}
              disabled={!canConfirm}
              data-testid="trust-confirm"
            >
              {busy === "checking"
                ? "Checking for changes…"
                : busy === "trusting"
                  ? "Trusting…"
                  : "Trust and load this configuration"}
            </Button>
          ) : null}
        </>
      }
    >
      <div className="flex flex-col gap-3" data-testid="trust-dialog">
        {project !== undefined ? (
          <div className="flex flex-col gap-0.5 text-sm">
            <span className="font-semibold">
              <Revealed exact breaks text={project.name} />
            </span>
            <Exact text={project.root} className="text-muted" />
          </div>
        ) : (
          <p className="text-sm text-muted">This project is not in the server's list.</p>
        )}
        <p className="text-sm">
          Trusting lets the files in this project's <code>.agentcode/</code> directory define the
          agents, commands and MCP servers the server runs for sessions in this project. Until then
          the server ignores them. Trust stays until it is revoked.
        </p>
        {done ? (
          <p role="status" className="flex items-center gap-1.5 text-sm text-ok">
            <Icon name="check" size={16} />
            Trusted. Its configuration is loaded for sessions in this project.
          </p>
        ) : alreadyTrusted ? (
          <p role="status" className="text-sm text-ok">
            This project is trusted.
          </p>
        ) : null}
        {changed ? (
          <p
            role="alert"
            className="rounded-md border-2 border-warn bg-warn/10 p-2 text-sm"
            data-testid="trust-changed"
          >
            The project's configuration changed after this dialog loaded it, so nothing was trusted.
            Below is what it holds now; review it again.
          </p>
        ) : null}
        {error !== null ? (
          <p role="alert" className="text-sm text-danger">
            {error}
          </p>
        ) : null}
        {info === null ? (
          <p className="text-sm text-muted">Not connected.</p>
        ) : !admin ? (
          <NoAdmin root={project?.root} />
        ) : null}
        {loadError !== null ? (
          <p role="alert" className="text-sm text-danger">
            The preview could not be loaded: {loadError}
          </p>
        ) : preview === null && info !== null ? (
          <p role="status" className="text-sm text-muted">
            Loading what this project defines…
          </p>
        ) : preview !== null ? (
          <ConfigPreview preview={preview} />
        ) : null}
      </div>
    </Dialog>
  );
}

/** Why this connection cannot trust the project, and how to do it on the server's machine. */
export function NoAdmin({
  root,
  action = "trust",
}: {
  readonly root: string | undefined;
  readonly action?: "trust" | "untrust";
}) {
  return (
    <div
      className="flex flex-col gap-1.5 rounded-md border border-line bg-raised p-2 text-sm"
      data-testid="trust-no-admin"
    >
      <p>
        This connection's token does not have the admin scope, so it cannot{" "}
        {action === "trust" ? "trust this project" : "revoke trust in this project"}. On the
        server's machine, run:
      </p>
      {root !== undefined ? (
        <Exact text={cliCommand(action, root)} className="rounded bg-surface p-1.5" />
      ) : (
        <code className="font-mono text-xs">agentcode projects {action} PATH</code>
      )}
      {action === "trust" ? (
        <p className="text-xs text-muted">It shows the same preview and asks before trusting.</p>
      ) : null}
    </div>
  );
}
