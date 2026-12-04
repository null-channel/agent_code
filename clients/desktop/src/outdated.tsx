// The notice for a server on this computer that an older version of the app left running.
// The shell replaces such a server by itself when nothing is going on in it (see
// src-tauri/src/older.rs); one with a turn running or a request waiting is left alone and
// reported here, with a button that restarts it. The app reconnects by itself afterwards.

import type { GlobalProps } from "@agentcode/web";
import { useEffect, useState } from "react";
import type { DesktopContext } from "./context";
import { errorText } from "./host";
import { LOCAL_URL } from "./servers";

/** `local_server_outdated` (see `Outdated` in src-tauri/src/older.rs). */
interface Outdated {
  /** Sessions with a turn running or a request waiting. */
  readonly busy: number;
}

const button =
  "rounded-md border border-line bg-surface px-3 py-1.5 text-sm hover:bg-raised focus-visible:outline-2 focus-visible:outline-accent disabled:opacity-60";

export function OutdatedServer({
  ctx,
  connection,
}: {
  readonly ctx: DesktopContext;
  readonly connection: GlobalProps["connection"];
}) {
  const [outdated, setOutdated] = useState<Outdated | null>(null);
  const [later, setLater] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const local = connection !== null && ctx.services.servers.current()?.url === LOCAL_URL;

  // Asked once the app is connected (the shell has looked by then), and again after each
  // reconnect.
  // biome-ignore lint/correctness/useExhaustiveDependencies: asked again for a new connection.
  useEffect(() => {
    if (!local) {
      setOutdated(null);
      return;
    }
    let live = true;
    ctx.host.invoke<Outdated | null>("local_server_outdated").then(
      (o) => {
        if (live) setOutdated(o);
      },
      () => {},
    );
    return () => {
      live = false;
    };
  }, [local, connection, ctx]);

  if (outdated === null || later) return null;

  const restart = () => {
    setBusy(true);
    setError(null);
    ctx.host.invoke<Outdated | null>("local_server_restart").then(
      (left) => {
        setBusy(false);
        setOutdated(left);
      },
      (e: unknown) => {
        setBusy(false);
        setError(errorText(e));
      },
    );
  };

  return (
    <div className="pointer-events-none fixed inset-x-0 top-0 z-40 flex justify-center p-3">
      <section
        aria-label="Server from an older version"
        data-desktop-outdated-server=""
        className="pointer-events-auto flex max-w-2xl flex-wrap items-center gap-x-3 gap-y-2 rounded-lg border border-line bg-surface px-4 py-3 text-sm text-fg shadow-lg"
      >
        <p className="min-w-0 flex-1 basis-64">
          The server on this computer is from an older version of the app. Restarting it interrupts{" "}
          {outdated.busy === 1 ? "1 session" : `${outdated.busy} sessions`} at work.
        </p>
        <button type="button" className={button} disabled={busy} onClick={restart}>
          {busy ? "Restarting…" : "Restart server"}
        </button>
        <button type="button" className={button} disabled={busy} onClick={() => setLater(true)}>
          Later
        </button>
        {error !== null ? (
          <p role="alert" className="basis-full text-danger">
            The server was not restarted: {error}
          </p>
        ) : null}
      </section>
    </div>
  );
}
