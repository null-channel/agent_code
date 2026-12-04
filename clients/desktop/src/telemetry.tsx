// The first-launch question (docs/metrics.md section 2.1): telemetry is off, and the desktop
// app asks about it exactly once, with No as the default. Only the server sends reports; this
// page sends nothing itself and only calls the local server's own telemetry methods.
//
// - It asks only while connected to "This computer" (the server whose telemetry it is),
//   with the admin scope that `telemetry/set` needs.
// - Not when the app has asked before (`TELEMETRY_ASKED_KEY` in the app's settings), nor
//   when the server has it recorded as asked (`agentcode setup` asked, or someone already
//   answered) or forced off (DO_NOT_TRACK); the first case is then recorded here too.
// - Any answer is recorded here and on the server (`telemetry/set` marks it asked), so the
//   question never comes back. Closing the dialog is No.

import type { TelemetryStatusResult } from "@agentcode/protocol";
import { type GlobalProps, ScrollArea, useFocusTrap } from "@agentcode/web";
import { useEffect, useId, useRef, useState } from "react";
import type { DesktopContext } from "./context";
import { errorText } from "./host";
import { LOCAL_URL } from "./servers";

/** The settings key recording that the question was asked, whatever the answer. */
export const TELEMETRY_ASKED_KEY = "agentcode.desktop.telemetryAsked";

/** The one sentence about what would be sent. */
export const WHAT_WOULD_BE_SENT =
  "If you say yes, this computer's agentcode server sends the project one small report a day of anonymous counts (version, operating system, kinds of clients and agents used, numbers of sessions and turns, features used and errors), never prompts, code, paths, names, token counts or costs.";

/** What `telemetry/status` says about asking: ask, already asked, or never ask. */
export function askState(status: TelemetryStatusResult): "ask" | "asked" | "skip" {
  const detail = (status.detail ?? {}) as { prompted?: unknown; forced_off?: unknown };
  if (detail.prompted === true) return "asked";
  if (detail.forced_off === true) return "skip";
  return "ask";
}

type Phase =
  | { readonly kind: "idle" }
  | { readonly kind: "asking"; readonly busy: boolean; readonly error: string | null }
  | { readonly kind: "done" };

function useFirstLaunch(ctx: DesktopContext, connection: GlobalProps["connection"]) {
  const [phase, setPhase] = useState<Phase>({ kind: "idle" });
  const checking = useRef(false);
  const asked = ctx.storage.getItem(TELEMETRY_ASKED_KEY) !== null;
  const local = ctx.services.connection.server?.url === LOCAL_URL;
  const current =
    connection !== null && connection.client === ctx.services.connection.getSnapshot();
  const admin = connection?.scopes.includes("admin") ?? false;
  useEffect(() => {
    if (asked || !local || !current || !admin || connection === null) return;
    if (phase.kind !== "idle" || checking.current) return;
    checking.current = true;
    connection.call("telemetry/status", {}).then(
      (status) => {
        const state = askState(status);
        if (state === "asked") ctx.storage.setItem(TELEMETRY_ASKED_KEY, "server");
        setPhase(state === "ask" ? { kind: "asking", busy: false, error: null } : { kind: "done" });
      },
      () => {
        // Asked again on the next connection.
        checking.current = false;
      },
    );
  }, [asked, local, current, admin, connection, phase.kind, ctx]);

  const answer = (enabled: boolean) => {
    if (connection === null) return;
    setPhase({ kind: "asking", busy: true, error: null });
    connection.call("telemetry/set", { enabled }).then(
      () => {
        ctx.storage.setItem(TELEMETRY_ASKED_KEY, enabled ? "yes" : "no");
        setPhase({ kind: "done" });
      },
      (error: unknown) => {
        if (!enabled) {
          // No needs nothing applied: telemetry is off already. Never ask again.
          ctx.storage.setItem(TELEMETRY_ASKED_KEY, "no");
          setPhase({ kind: "done" });
          return;
        }
        setPhase({ kind: "asking", busy: false, error: errorText(error) });
      },
    );
  };
  return { phase, answer };
}

const button =
  "rounded-md border border-line bg-surface px-3 py-1.5 text-sm hover:bg-raised disabled:opacity-50";

/** The question, as a global component of the desktop feature. */
export function TelemetryQuestion({
  ctx,
  connection,
}: {
  readonly ctx: DesktopContext;
  readonly connection: GlobalProps["connection"];
}) {
  const { phase, answer } = useFirstLaunch(ctx, connection);
  const [preview, setPreview] = useState<{ text: string } | { error: string } | null>(null);
  const titleId = useId();
  const textId = useId();
  const panel = useRef<HTMLDivElement>(null);
  const no = useRef<HTMLButtonElement>(null);
  const shown = phase.kind === "asking" && connection !== null;
  // As the app's own dialogs: No has the focus, Tab stays inside, Escape (from wherever the
  // focus is) answers No, and the focus goes back where it was.
  useFocusTrap(shown, panel, {
    onEscape: () => {
      if (phase.kind === "asking" && !phase.busy) answer(false);
    },
    initialFocus: () => no.current,
  });
  if (phase.kind !== "asking" || connection === null) return null;

  const showPreview = () => {
    connection.call("telemetry/preview", {}).then(
      (r) => setPreview({ text: JSON.stringify(r.report, null, 2) }),
      (e: unknown) => setPreview({ error: errorText(e) }),
    );
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4">
      <div
        ref={panel}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={textId}
        tabIndex={-1}
        data-desktop-telemetry-question=""
        className="flex max-h-full w-full max-w-lg flex-col gap-3 overflow-auto rounded-lg border border-line bg-surface p-5 text-fg shadow-xl outline-none"
      >
        <h2 id={titleId} className="text-base font-semibold">
          Send anonymous usage counts?
        </h2>
        <p id={textId} className="text-sm">
          {WHAT_WOULD_BE_SENT}
        </p>
        <p className="text-sm text-muted">
          You are asked once. Settings, Telemetry changes it later and lists every report sent.
        </p>
        {preview === null ? (
          <div>
            <button type="button" className={button} onClick={showPreview}>
              Show exactly what a report would contain
            </button>
          </div>
        ) : "text" in preview ? (
          <section aria-label="The next report">
            {/* A Tab stop while it scrolls, so the arrow keys and Page Up and Down move it. */}
            <ScrollArea
              as="pre"
              label="Report text"
              className="max-h-64 overflow-auto rounded-md border border-line bg-raised p-2 font-mono text-xs"
            >
              {preview.text}
            </ScrollArea>
          </section>
        ) : (
          <p role="alert" className="text-sm text-danger">
            The report could not be shown: {preview.error}
          </p>
        )}
        {phase.error !== null ? (
          <p role="alert" className="text-sm text-danger">
            Telemetry could not be turned on: {phase.error}
          </p>
        ) : null}
        <div className="flex justify-end gap-2">
          <button
            type="button"
            className={button}
            disabled={phase.busy}
            onClick={() => answer(true)}
          >
            Yes, send them
          </button>
          <button
            ref={no}
            type="button"
            className={`${button} border-accent font-medium`}
            disabled={phase.busy}
            onClick={() => answer(false)}
          >
            No
          </button>
        </div>
      </div>
    </div>
  );
}
