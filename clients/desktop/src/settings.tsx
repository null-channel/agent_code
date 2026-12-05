// Settings > Desktop: the local server, how to reach servers over ssh, notifications, and
// where the app keeps things. Servers themselves (this computer, ssh, WebSocket) are added
// and removed on the web app's own Servers page, which accepts the desktop's addresses.
// Uses the web app's colour tokens; no components of its own beyond plain elements.
//
// Under the Vim keys (docs/keyboard.md 3.9) the page's rows are its control and the paths
// worth copying: `j` and `k` go from one to the next, Enter and Space act on the control,
// `yy` copies a path. The page is drawn in the settings route's own pane, so only rows are
// marked here.

import { ControlRow, rowAttrs } from "@agentcode/web";
import { type ReactNode, useSyncExternalStore } from "react";
import type { DesktopContext } from "./context";
import { LOCAL_URL } from "./servers";

function Section({ title, children }: { readonly title: string; readonly children: ReactNode }) {
  return (
    <section className="flex flex-col gap-2">
      <h2 className="text-sm font-semibold">{title}</h2>
      {children}
    </section>
  );
}

const code = "font-mono break-all";

export function DesktopSettings({ ctx }: { readonly ctx: DesktopContext }) {
  const prefs = useSyncExternalStore(ctx.prefs.subscribe, ctx.prefs.getSnapshot);
  const { info, services } = ctx;
  const state = useSyncExternalStore(services.servers.subscribe, services.servers.getSnapshot);
  const local = state.servers.find((s) => s.url === LOCAL_URL);
  return (
    <div className="flex min-w-0 flex-col gap-6">
      <Section title="This computer">
        <p className="text-sm text-muted" {...rowAttrs("socket", { copy: info.socket })}>
          The local server is reached through its socket,{" "}
          <code className={code}>{info.socket}</code>, with no port and no token. The app starts it
          when it is not running; it keeps running after the app quits.
        </p>
        <p
          className="text-sm"
          {...(info.binary !== null ? rowAttrs("program", { copy: info.binary.path }) : {})}
        >
          {info.binary !== null ? (
            <>
              Program: <code className={code}>{info.binary.path}</code> (
              {info.binary.source === "bundled" ? "installed with the app" : "found on PATH"})
            </>
          ) : (
            <span className="text-warn">
              The agentcode program was not found, so the app cannot start a local server.
            </span>
          )}
        </p>
        {local === undefined ? (
          <p className="text-sm text-muted" {...rowAttrs("local-address", { copy: LOCAL_URL })}>
            “This computer” is not in your server list. Add it on the Servers page with the address{" "}
            <code className={code}>{LOCAL_URL}</code>; it also comes back when the app starts.
          </p>
        ) : null}
      </Section>
      <Section title="Servers over ssh">
        <p className="text-sm text-muted">
          Add one on the Servers page with an address such as{" "}
          <code className={code}>ssh://user@devbox</code> (a host, user@host or an alias from your
          ssh config). The app runs{" "}
          <code className={code}>ssh -T host agentcode connect --stdio</code>: no port and no token,
          only your ssh keys or agent. A password prompt cannot be answered here, and{" "}
          <code className={code}>agentcode</code> must be on the remote PATH.
        </p>
      </Section>
      <Section title="Notifications">
        <ControlRow id="notifications">
          <label className="flex items-center gap-2 text-sm">
            <input
              type="checkbox"
              checked={prefs.notifications}
              onChange={(e) => ctx.prefs.setNotifications(e.target.checked)}
            />
            Notify me when a session finishes a turn or needs an answer while this window is in the
            background
          </label>
        </ControlRow>
        {!info.notificationClick ? (
          <p className="text-xs text-muted">
            On this system, clicking a notification does not open its session.
          </p>
        ) : null}
      </Section>
      <Section title="Where things are kept">
        <p className="text-sm text-muted" {...rowAttrs("data-dir", { copy: info.dataDir })}>
          The server list and settings are in <code className={code}>{info.dataDir}</code>. Tokens
          are in{" "}
          {info.secretStore === "keychain"
            ? "your system's credential store"
            : "a file there that only you can read (no credential store answered)"}
          . The app checks for no updates, sends no analytics and no crash reports, and connects to
          nothing but the servers in your list. Telemetry is a setting of each server, under
          Telemetry.
        </p>
        <p className="text-xs text-muted">agentcode desktop {info.version}</p>
      </Section>
    </div>
  );
}
