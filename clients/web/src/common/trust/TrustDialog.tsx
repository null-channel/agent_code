// The trust dialog: what trusting a project would load (`project/config`), shown exactly,
// and a button to trust it. Opened only by the person (a marker, a banner, an error's
// button), never on its own.
//
// The confirm button is not the default action: nothing is focused on open, Enter submits
// nothing, and Cancel comes first. On confirm `project/trust` is called with the digest of
// the preview shown, so the server trusts exactly that: when the files changed since, it
// refuses (`conflict`), nothing is trusted, and the new preview is shown instead. A server
// that gives no digest gets the older check: the preview is fetched again and compared with
// what was shown before trusting. Every attempt carries an idempotency key. Without the
// admin scope the preview is still shown, with how to trust the project from the command
// line on the server's machine.

import type { ProjectConfigResult, ProjectId } from "@agentcode/protocol";
import { useEffect, useRef, useState } from "react";
import { Button } from "../components/Button";
import { Dialog } from "../components/Dialog";
import { useConnectionInfo, useServerView } from "../hooks/app";
import { hasScope } from "../hooks/capabilities";
import { Icon } from "../icons/icons";
import { Revealed } from "../text/Revealed";
import { ConfigPreview, Exact } from "./ConfigPreview";
import { PreviewSummary } from "./Rules";
import {
  cliCommand,
  errorMessage,
  isForbidden,
  isStalePreview,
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
  // When the configuration changed, the notice saying so is brought into view: the person
  // may have scrolled to the end before confirming.
  const changedNotice = useRef<HTMLParagraphElement>(null);
  useEffect(() => {
    void preview;
    const el = changedNotice.current;
    if (changed && el !== null && typeof el.scrollIntoView === "function") {
      el.scrollIntoView({ block: "nearest" });
    }
  }, [changed, preview]);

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

  /** The configuration changed since it was shown: show what it holds now, trust nothing. */
  const replaceShown = (again: ProjectConfigResult) => {
    key.current = null;
    setPreview(again);
    setChanged(true);
    setHolding(true);
    if (holdTimer.current !== null) clearTimeout(holdTimer.current);
    holdTimer.current = setTimeout(() => setHolding(false), CHANGED_HOLD_MS);
  };

  const confirm = async () => {
    if (call === undefined || preview === null || busy !== null || holding) return;
    const shown = preview;
    const digest = shown.digest;
    setError(null);
    setChanged(false);
    try {
      if (digest === undefined) {
        // An older server: no digest, so read the preview again and compare.
        setBusy("checking");
        const again = await call("project/config", { project_id: projectId });
        if (!samePreview(shown, again)) {
          replaceShown(again);
          return;
        }
      }
      setBusy("trusting");
      key.current ??= newIdempotencyKey();
      try {
        await call("project/trust", {
          project_id: projectId,
          trusted: true,
          ...(digest !== undefined ? { digest } : {}),
          idempotency_key: key.current,
        });
      } catch (err) {
        if (digest === undefined || !isStalePreview(err)) throw err;
        // Refused: the files no longer match what was shown. Show them as they are now.
        key.current = null;
        setBusy("checking");
        let again: ProjectConfigResult;
        try {
          again = await call("project/config", { project_id: projectId });
        } catch (loadErr) {
          setPreview(null);
          setChanged(true);
          setLoadError(errorMessage(loadErr));
          return;
        }
        replaceShown(again);
        return;
      }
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
        {preview !== null ? <PreviewSummary preview={preview} /> : null}
        <p className="text-sm">
          Trusting lets the files in this project's <code>.agentcode/</code> directory define the
          agents, commands, MCP servers and permission rules the server uses for sessions in this
          project. Until then the server ignores them. Trust stays until it is revoked.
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
            ref={changedNotice}
            role="alert"
            className="scroll-mt-3 rounded-md border-2 border-warn bg-warn/10 p-2 text-sm"
            data-testid="trust-changed"
          >
            The project's configuration changed since it was shown here, so nothing was trusted.
            Below is what it holds now; review it again before trusting it.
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
        <CopyableCommand command={cliCommand(action, root)} />
      ) : (
        <code className="font-mono text-xs">agentcode projects {action} PATH</code>
      )}
      {action === "trust" ? (
        <p className="text-xs text-muted">It shows the same preview and asks before trusting.</p>
      ) : null}
    </div>
  );
}

/**
 * A command to run on the server's machine, drawn exactly, with a button that copies its
 * real characters. Copying a selection of it copies the real characters too, never the
 * labels of the markers that make hidden characters visible.
 */
function CopyableCommand({ command }: { readonly command: string }) {
  const [copied, setCopied] = useState<"yes" | "failed" | null>(null);
  const copy = async () => {
    const clip = typeof navigator !== "undefined" ? navigator.clipboard : undefined;
    try {
      if (clip === undefined) throw new Error("no clipboard");
      await clip.writeText(command);
      setCopied("yes");
    } catch {
      setCopied("failed");
    }
  };
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-start gap-2 rounded bg-surface p-1.5">
        <Exact text={command} className="min-w-0 flex-1" copyable />
        <Button size="sm" icon="copy" onClick={() => void copy()} data-testid="trust-copy-command">
          Copy
        </Button>
      </div>
      {copied === "yes" ? (
        <p role="status" className="text-xs text-ok">
          Copied.
        </p>
      ) : copied === "failed" ? (
        <p role="status" className="text-xs text-muted">
          This page cannot use the clipboard. Select the command and copy it instead.
        </p>
      ) : null}
    </div>
  );
}
