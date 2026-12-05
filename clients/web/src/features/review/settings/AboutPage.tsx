// Settings, About: versions of this web UI and of the server, the protocol versions both
// speak, and the licence. Each line is a row for the Vim keys; `yy` copies its value.

import { PROTOCOL_VERSION, type ServerInfoResult } from "@agentcode/protocol";
import type { ReactNode } from "react";
import { APP_VERSION, cx, formatDateTime } from "../../../common";
import type { SettingsPageProps } from "../../../extensions/types";
import { connectionKey, useLoad } from "../shared/load";
import { LoadState } from "../shared/ui";
import { ROW_FOCUS, settingRowAttrs, useSettingRows } from "./rows";

/** One line of the list: a term and its value, a row whose `yy` copies `copy`. */
function Entry({
  id,
  term,
  copy,
  className,
  children,
  ...data
}: {
  readonly id: string;
  readonly term: string;
  readonly copy: string;
  readonly className?: string;
  readonly children: ReactNode;
  readonly [attr: `data-${string}`]: string;
}) {
  return (
    <div
      className={cx("col-span-2 grid grid-cols-subgrid", ROW_FOCUS)}
      {...settingRowAttrs(id, copy)}
    >
      <dt className="text-muted">{term}</dt>
      <dd className={className} {...data}>
        {children}
      </dd>
    </div>
  );
}

export function AboutPage({ connection }: SettingsPageProps) {
  useSettingRows();
  const call = connection?.call;
  const conn = connectionKey(connection);
  const [info] = useLoad(conn === null ? null : `info|${conn}`, () => {
    if (call === undefined) return Promise.reject(new Error("Not connected."));
    return call("server/info", {});
  });
  const server = connection?.server;
  const web = `agentcode web ${APP_VERSION}`;

  return (
    <div className="flex flex-col gap-4 text-sm">
      <dl className="grid grid-cols-[max-content_1fr] gap-x-6 gap-y-1">
        <Entry id="web" term="Web UI" copy={web} data-about="web-version">
          {web}
        </Entry>
        <Entry
          id="client-protocol"
          term="Protocol (this UI)"
          copy={String(PROTOCOL_VERSION)}
          data-about="client-protocol"
        >
          {PROTOCOL_VERSION}
        </Entry>
        {server !== undefined ? (
          <>
            <Entry
              id="server"
              term="Server"
              copy={`${server.server.name} · agentcode ${server.server.version}`}
              data-about="server-version"
            >
              {server.server.name} · agentcode {server.server.version}
            </Entry>
            {server.server.built_at !== undefined ? (
              // Two builds of one version differ in this: it says which one is running.
              <Entry
                id="server-built"
                term="Server built"
                copy={server.server.built_at}
                data-about="server-built"
              >
                <time dateTime={server.server.built_at}>
                  {formatDateTime(server.server.built_at)}
                </time>
              </Entry>
            ) : null}
            <Entry id="server-id" term="Server id" copy={server.server.id} className="font-mono">
              {server.server.id}
            </Entry>
            <Entry
              id="protocol"
              term="Protocol (this connection)"
              copy={String(server.protocol)}
              data-about="protocol"
            >
              {server.protocol}
            </Entry>
          </>
        ) : (
          <Entry id="server" term="Server" copy="Not connected">
            Not connected
          </Entry>
        )}
        {info.state === "ok" ? <ServerInfo info={info.value} /> : null}
      </dl>
      {connection !== null ? <LoadState loaded={info} what="server details" /> : null}
      <section
        aria-label="Licence"
        className={cx("flex flex-col gap-1", ROW_FOCUS)}
        {...settingRowAttrs("licence")}
      >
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

function ServerInfo({ info }: { readonly info: ServerInfoResult }) {
  const listening =
    info.transports.map((t) => `${t.kind} ${t.address}${t.tls ? " (TLS)" : ""}`).join(", ") || "—";
  return (
    <>
      <Entry id="server-protocol" term="Highest protocol (server)" copy={String(info.protocol)}>
        {info.protocol}
      </Entry>
      <Entry id="started" term="Running since" copy={info.started_at}>
        {formatDateTime(info.started_at)}
      </Entry>
      <Entry id="listening" term="Listening on" copy={listening} className="font-mono">
        {listening}
      </Entry>
      <Entry
        id="config"
        term="Configuration"
        copy={info.config_dir}
        className="font-mono break-all"
      >
        {info.config_dir}
      </Entry>
      <Entry id="data" term="Data" copy={info.data_dir} className="font-mono break-all">
        {info.data_dir}
      </Entry>
    </>
  );
}
