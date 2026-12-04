// Settings, About: versions of this web UI and of the server, the protocol versions both
// speak, and the licence.

import { PROTOCOL_VERSION } from "@agentcode/protocol";
import { APP_VERSION, formatDateTime } from "../../../common";
import type { SettingsPageProps } from "../../../extensions/types";
import { connectionKey, useLoad } from "../shared/load";
import { LoadState } from "../shared/ui";

export function AboutPage({ connection }: SettingsPageProps) {
  const call = connection?.call;
  const conn = connectionKey(connection);
  const [info] = useLoad(conn === null ? null : `info|${conn}`, () => {
    if (call === undefined) return Promise.reject(new Error("Not connected."));
    return call("server/info", {});
  });
  const server = connection?.server;

  return (
    <div className="flex flex-col gap-4 text-sm">
      <dl className="grid grid-cols-[max-content_1fr] gap-x-6 gap-y-1">
        <dt className="text-muted">Web UI</dt>
        <dd data-about="web-version">agentcode web {APP_VERSION}</dd>
        <dt className="text-muted">Protocol (this UI)</dt>
        <dd data-about="client-protocol">{PROTOCOL_VERSION}</dd>
        {server !== undefined ? (
          <>
            <dt className="text-muted">Server</dt>
            <dd data-about="server-version">
              {server.server.name} · agentcode {server.server.version}
            </dd>
            {server.server.built_at !== undefined ? (
              <>
                {/* Two builds of one version differ in this: it says which one is running. */}
                <dt className="text-muted">Server built</dt>
                <dd data-about="server-built">
                  <time dateTime={server.server.built_at}>
                    {formatDateTime(server.server.built_at)}
                  </time>
                </dd>
              </>
            ) : null}
            <dt className="text-muted">Server id</dt>
            <dd className="font-mono">{server.server.id}</dd>
            <dt className="text-muted">Protocol (this connection)</dt>
            <dd data-about="protocol">{server.protocol}</dd>
          </>
        ) : (
          <>
            <dt className="text-muted">Server</dt>
            <dd>Not connected</dd>
          </>
        )}
        {info.state === "ok" ? (
          <>
            <dt className="text-muted">Highest protocol (server)</dt>
            <dd>{info.value.protocol}</dd>
            <dt className="text-muted">Running since</dt>
            <dd>{formatDateTime(info.value.started_at)}</dd>
            <dt className="text-muted">Listening on</dt>
            <dd className="font-mono">
              {info.value.transports
                .map((t) => `${t.kind} ${t.address}${t.tls ? " (TLS)" : ""}`)
                .join(", ") || "—"}
            </dd>
            <dt className="text-muted">Configuration</dt>
            <dd className="font-mono break-all">{info.value.config_dir}</dd>
            <dt className="text-muted">Data</dt>
            <dd className="font-mono break-all">{info.value.data_dir}</dd>
          </>
        ) : null}
      </dl>
      {connection !== null ? <LoadState loaded={info} what="server details" /> : null}
      <section aria-label="Licence" className="flex flex-col gap-1">
        <h3 className="font-semibold">Licence</h3>
        <p data-about="licence">
          agentcode is free software under the Apache License, Version 2.0 (Apache-2.0). The server,
          this web UI and every other client are under the same licence.
        </p>
        <p className="text-muted">
          This UI contains no telemetry, analytics or error reporting, and loads nothing from other
          hosts.
        </p>
      </section>
    </div>
  );
}
