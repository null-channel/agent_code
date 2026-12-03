// Settings > Desktop: the local server, servers reached over ssh, notifications, and where
// the app keeps things. Uses the web app's colour tokens; no components of its own beyond
// plain elements.

import { type FormEvent, type ReactNode, useState, useSyncExternalStore } from "react";
import type { DesktopContext } from "./context";
import { checkSshDestination, LOCAL_URL, sshUrl } from "./servers";

const button =
  "rounded-md border border-line bg-surface px-2.5 py-1 text-sm hover:bg-raised disabled:opacity-50";
const input = "min-w-0 rounded-md border border-line bg-surface px-2 py-1 text-sm";

function Section({ title, children }: { readonly title: string; readonly children: ReactNode }) {
  return (
    <section className="flex flex-col gap-2">
      <h2 className="text-sm font-semibold">{title}</h2>
      {children}
    </section>
  );
}

function SshServers({ ctx }: { readonly ctx: DesktopContext }) {
  const { servers } = ctx.services;
  const state = useSyncExternalStore(servers.subscribe, servers.getSnapshot);
  const ssh = state.servers.filter((s) => s.url.startsWith("ssh://"));
  const [destination, setDestination] = useState("");
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);

  const add = (e: FormEvent) => {
    e.preventDefault();
    const url = sshUrl(destination);
    if (url === null) {
      setError("Give a host, user@host or an alias from your ssh config, without spaces.");
      return;
    }
    const host = checkSshDestination(destination) ?? destination;
    servers.add({ name: name.trim() === "" ? host : name.trim(), url });
    setDestination("");
    setName("");
    setError(null);
  };

  return (
    <Section title="Servers over ssh">
      <p className="text-sm text-muted">
        The app runs <code className="font-mono">ssh -T host agentcode connect --stdio</code>: no
        port and no token, only your ssh keys or agent. A password prompt cannot be answered here.
      </p>
      <ul className="flex flex-col divide-y divide-line rounded-md border border-line">
        {ssh.map((s) => (
          <li key={s.id} className="flex items-center gap-2 p-2">
            <div className="min-w-0 flex-1">
              <p className="truncate text-sm">{s.name}</p>
              <p className="truncate font-mono text-xs text-muted">{s.url}</p>
            </div>
            {s.id !== state.currentId ? (
              <button type="button" className={button} onClick={() => servers.setCurrent(s.id)}>
                Use
              </button>
            ) : null}
            <button type="button" className={button} onClick={() => servers.remove(s.id)}>
              Remove
            </button>
          </li>
        ))}
        {ssh.length === 0 ? <li className="p-2 text-sm text-muted">None yet.</li> : null}
      </ul>
      <form className="flex flex-wrap items-end gap-2" onSubmit={add}>
        <label className="flex flex-col gap-1 text-xs text-muted">
          Host
          <input
            className={input}
            value={destination}
            placeholder="user@devbox"
            onChange={(e) => setDestination(e.target.value)}
            aria-invalid={error !== null}
            aria-describedby={error !== null ? "desktop-ssh-error" : undefined}
          />
        </label>
        <label className="flex flex-col gap-1 text-xs text-muted">
          Name (optional)
          <input className={input} value={name} onChange={(e) => setName(e.target.value)} />
        </label>
        <button type="submit" className={button}>
          Add ssh server
        </button>
      </form>
      {error !== null ? (
        <p id="desktop-ssh-error" role="alert" className="text-sm text-danger">
          {error}
        </p>
      ) : null}
    </Section>
  );
}

export function DesktopSettings({ ctx }: { readonly ctx: DesktopContext }) {
  const prefs = useSyncExternalStore(ctx.prefs.subscribe, ctx.prefs.getSnapshot);
  const { info, services } = ctx;
  const state = useSyncExternalStore(services.servers.subscribe, services.servers.getSnapshot);
  const local = state.servers.find((s) => s.url === LOCAL_URL);
  return (
    <div className="flex flex-col gap-6">
      <Section title="This computer">
        <p className="text-sm text-muted">
          The local server is reached through its socket,{" "}
          <code className="font-mono">{info.socket}</code>, with no port and no token. The app
          starts it when it is not running.
        </p>
        <p className="text-sm">
          {info.binary !== null ? (
            <>
              Program: <code className="font-mono">{info.binary.path}</code> (
              {info.binary.source === "bundled" ? "shipped with the app" : "found on PATH"})
            </>
          ) : (
            <span className="text-warn">
              The agentcode program was not found, so the app cannot start a local server.
            </span>
          )}
        </p>
        {local === undefined ? (
          <div>
            <button
              type="button"
              className={button}
              onClick={() => services.servers.add({ name: "This computer", url: LOCAL_URL })}
            >
              Add “This computer” again
            </button>
          </div>
        ) : null}
      </Section>
      <SshServers ctx={ctx} />
      <Section title="Notifications">
        <label className="flex items-center gap-2 text-sm">
          <input
            type="checkbox"
            checked={prefs.notifications}
            onChange={(e) => ctx.prefs.setNotifications(e.target.checked)}
          />
          Notify me when a session finishes a turn or needs an answer while this window is in the
          background
        </label>
        {!info.notificationClick ? (
          <p className="text-xs text-muted">
            On this system, clicking a notification does not open its session.
          </p>
        ) : null}
      </Section>
      <Section title="Where things are kept">
        <p className="text-sm text-muted">
          The server list and settings are in <code className="font-mono">{info.dataDir}</code>.
          Tokens are in{" "}
          {info.secretStore === "keychain"
            ? "your system's credential store"
            : "a file there that only you can read (no credential store was found)"}
          . The app checks for no updates, sends no analytics and no crash reports, and connects to
          nothing but the servers listed here.
        </p>
        <p className="text-xs text-muted">agentcode desktop {info.version}</p>
      </Section>
    </div>
  );
}
