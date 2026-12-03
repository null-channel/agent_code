// Settings, Telemetry (docs/metrics.md section 2): the status and why, exactly what the next
// report would contain, the log of every report sent, resetting the install id, and turning
// it on or off, which asks first and says in one sentence what is sent. Only the server
// sends; this page contains no telemetry of its own.

import type { TelemetryLogEntry, TelemetryStatusResult } from "@agentcode/protocol";
import { useState } from "react";
import { Button, CodeBlock, Dialog, formatDateTime, hasScope } from "../../../common";
import type { ConnectionInfo, SettingsPageProps } from "../../../extensions/types";
import { connectionKey, useLoad } from "../shared/load";
import { ErrorLine, LoadState, Muted } from "../shared/ui";

/** The one sentence said before turning telemetry on. */
export const WHAT_IS_SENT =
  "Once a day the server sends the project one small JSON report of counts for the previous day (version, operating system, kinds of clients and agents used, sessions and turns, features used and errors), with a random install id, and never prompts, code, paths, names, token counts or costs.";

/** Entries asked for per page of the log. */
const LOG_PAGE = 20;

function json(value: unknown): string {
  return JSON.stringify(value, null, 2);
}

export function TelemetryPage({ connection }: SettingsPageProps) {
  if (connection === null) return <Muted>Not connected.</Muted>;
  // Keyed by server: nothing loaded from one server is shown or acted on under another.
  return <Telemetry key={connection.server.server.id} connection={connection} />;
}

function Telemetry({ connection }: { readonly connection: ConnectionInfo }) {
  const { call } = connection;
  const admin = hasScope(connection.scopes, "admin");
  const conn = connectionKey(connection);
  const [status, reloadStatus, setStatus] = useLoad(`status|${conn}`, () =>
    call("telemetry/status", {}),
  );
  const [preview, reloadPreview] = useLoad(`preview|${conn}`, () => call("telemetry/preview", {}));
  const [asking, setAsking] = useState<"on" | "off" | "reset" | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);

  const act = (run: () => Promise<TelemetryStatusResult>) => {
    setAsking(null);
    setBusy(true);
    setError(null);
    run().then(
      (s) => {
        setStatus(s);
        setBusy(false);
        reloadPreview();
      },
      (e: unknown) => {
        setError(e);
        setBusy(false);
      },
    );
  };

  return (
    <div className="flex flex-col gap-6">
      <p className="text-sm text-muted">
        Telemetry is how the software is used, sent to the project maintainers only if you turn it
        on. It is separate from usage, which is about your agents and never leaves your server.
      </p>

      <section aria-label="Status" className="flex flex-col gap-2">
        <h3 className="text-sm font-semibold">Status</h3>
        <LoadState loaded={status} what="the status" />
        {status.state === "ok" ? (
          <>
            <dl className="grid grid-cols-[max-content_1fr] gap-x-4 gap-y-1 text-sm">
              <dt className="text-muted">Telemetry</dt>
              <dd data-telemetry={status.value.enabled ? "on" : "off"} className="font-medium">
                {status.value.enabled ? "On" : "Off"}
              </dd>
              <dt className="text-muted">Why</dt>
              <dd>{status.value.reason}</dd>
              <dt className="text-muted">Endpoint</dt>
              <dd className="font-mono break-all">
                {status.value.endpoint ?? "None configured: nothing is sent"}
              </dd>
              <dt className="text-muted">Last report</dt>
              <dd>
                {status.value.last_report_at !== undefined
                  ? formatDateTime(status.value.last_report_at)
                  : "Never"}
              </dd>
            </dl>
            {admin ? (
              <div className="flex flex-wrap gap-2">
                <Button
                  variant={status.value.enabled ? "secondary" : "primary"}
                  disabled={busy}
                  onClick={() => setAsking(status.value.enabled ? "off" : "on")}
                >
                  {status.value.enabled ? "Turn off…" : "Turn on…"}
                </Button>
                <Button disabled={busy} onClick={() => setAsking("reset")}>
                  Reset install id…
                </Button>
                <Button variant="ghost" icon="refresh" onClick={reloadStatus}>
                  Refresh
                </Button>
              </div>
            ) : (
              <p className="text-xs text-muted">
                Turning telemetry on or off and resetting the install id need the admin scope.
              </p>
            )}
          </>
        ) : null}
        {error !== null ? <ErrorLine error={error} /> : null}
      </section>

      <section aria-label="Preview" className="flex flex-col gap-2">
        <h3 className="text-sm font-semibold">Preview</h3>
        <p className="text-sm text-muted">Exactly what the next report would contain.</p>
        <LoadState loaded={preview} what="the preview" />
        {preview.state === "ok" ? (
          <CodeBlock code={json(preview.value.report)} language="json" />
        ) : null}
      </section>

      <TelemetryLog connection={connection} />

      {asking === "on" ? (
        <Dialog
          open
          onClose={() => setAsking(null)}
          title="Turn telemetry on?"
          footer={
            <>
              <Button onClick={() => setAsking(null)}>No</Button>
              <Button
                variant="primary"
                onClick={() => act(() => call("telemetry/set", { enabled: true }))}
              >
                Turn on
              </Button>
            </>
          }
        >
          <p className="text-sm" data-testid="telemetry-what">
            {WHAT_IS_SENT}
          </p>
        </Dialog>
      ) : null}
      {asking === "off" ? (
        <Dialog
          open
          onClose={() => setAsking(null)}
          title="Turn telemetry off?"
          footer={
            <>
              <Button onClick={() => setAsking(null)}>Cancel</Button>
              <Button
                variant="primary"
                onClick={() => act(() => call("telemetry/set", { enabled: false }))}
              >
                Turn off
              </Button>
            </>
          }
        >
          <p className="text-sm">
            Nothing more is collected or sent. The log of past reports stays.
          </p>
        </Dialog>
      ) : null}
      {asking === "reset" ? (
        <Dialog
          open
          onClose={() => setAsking(null)}
          title="Reset the install id?"
          footer={
            <>
              <Button onClick={() => setAsking(null)}>Cancel</Button>
              <Button variant="primary" onClick={() => act(() => call("telemetry/reset_id", {}))}>
                Reset
              </Button>
            </>
          }
        >
          <p className="text-sm">
            The random id that ties this server's reports together is replaced by a new one, so
            later reports cannot be linked to earlier ones.
          </p>
        </Dialog>
      ) : null}
    </div>
  );
}

function TelemetryLog({ connection }: { readonly connection: ConnectionInfo }) {
  const [first] = useLoad(`log|${connectionKey(connection)}`, () =>
    connection.call("telemetry/log", { limit: LOG_PAGE }),
  );
  const [older, setOlder] = useState<{ items: TelemetryLogEntry[]; cursor?: string } | null>(null);
  const [error, setError] = useState<unknown>(null);
  const items =
    first.state === "ok"
      ? [...first.value.items, ...(older?.items ?? [])]
      : ([] as TelemetryLogEntry[]);
  const cursor =
    older !== null ? older.cursor : first.state === "ok" ? first.value.next_cursor : undefined;

  const more = () => {
    if (cursor === undefined) return;
    connection.call("telemetry/log", { limit: LOG_PAGE, cursor }).then(
      (r) =>
        setOlder((o) => ({
          items: [...(o?.items ?? []), ...r.items],
          ...(r.next_cursor !== undefined ? { cursor: r.next_cursor } : {}),
        })),
      setError,
    );
  };

  return (
    <section aria-label="Log" className="flex flex-col gap-2">
      <h3 className="text-sm font-semibold">Log</h3>
      <p className="text-sm text-muted">Every report this server has sent, kept on the server.</p>
      <LoadState loaded={first} what="the log" />
      {first.state === "ok" && items.length === 0 ? (
        <Muted>No reports have been sent.</Muted>
      ) : null}
      {items.length > 0 ? (
        <ul className="flex flex-col gap-1">
          {items.map((e, i) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: two reports may share a time.
            <li key={`${e.sent_at}:${i}`}>
              <details className="rounded-md border border-line">
                <summary className="cursor-pointer px-3 py-1.5 text-sm">
                  Sent {formatDateTime(e.sent_at)}
                </summary>
                <div className="p-2">
                  <CodeBlock code={json(e.report)} language="json" />
                </div>
              </details>
            </li>
          ))}
        </ul>
      ) : null}
      {error !== null ? <ErrorLine error={error} /> : null}
      {cursor !== undefined ? (
        <div>
          <Button size="sm" onClick={more}>
            Show older reports
          </Button>
        </div>
      ) : null}
    </section>
  );
}
