// Connection descriptions for Settings > Connection and the reconnect banner.

import type { ConnectionStatus } from "@agentcode/client";
import { useEffect, useState } from "react";
import { Button } from "../../common/components/Button";
import { cx } from "../../common/components/cx";
import { useApp, useConnectionStatus, useStore } from "../../common/hooks/app";
import { ServerDialog } from "./ServerDialog";

/** A one-line description of a status. */
export function describeStatus(status: ConnectionStatus, serverName: string | null): string {
  switch (status.state) {
    case "idle":
      return serverName === null ? "No server chosen" : `Not connected to ${serverName}`;
    case "connecting":
      return status.attempt > 1
        ? `Connecting to ${serverName ?? "the server"} (attempt ${status.attempt})…`
        : `Connecting to ${serverName ?? "the server"}…`;
    case "connected":
      return `Connected to ${status.handshake.initialize.server.name}`;
    case "disconnected":
      return `Disconnected: ${status.reason}`;
    case "closed":
      return "Connection closed";
  }
}

/** Seconds until the next attempt, counting down. */
function useCountdown(status: ConnectionStatus): number | null {
  const retryInMs = status.state === "disconnected" ? status.retryInMs : null;
  const [left, setLeft] = useState<number | null>(null);
  useEffect(() => {
    if (retryInMs === null) {
      setLeft(null);
      return;
    }
    const until = Date.now() + retryInMs;
    const tick = () => setLeft(Math.max(0, Math.ceil((until - Date.now()) / 1000)));
    tick();
    const timer = setInterval(tick, 500);
    return () => clearInterval(timer);
  }, [retryInMs]);
  return left;
}

/** The banner over the main area while not connected. Renders nothing when connected. */
export function ConnectionBanner() {
  const { servers, connection } = useApp();
  const status = useConnectionStatus();
  const state = useStore(servers);
  const server = state.servers.find((s) => s.id === state.currentId) ?? null;
  const left = useCountdown(status);
  const [dialog, setDialog] = useState<"add" | "edit" | null>(null);

  if (status.state === "connected") return null;

  const stopped = status.state === "disconnected" && status.retryInMs === null;
  let message: string;
  if (server === null) message = "Add a server to start.";
  else if (status.state === "disconnected") {
    message = stopped
      ? `Disconnected from ${server.name}: ${status.reason}`
      : `Disconnected from ${server.name}: ${status.reason}. Retrying${left !== null ? ` in ${left}s` : ""}.`;
  } else message = describeStatus(status, server.name);

  return (
    <div
      role="status"
      aria-live="polite"
      className={cx(
        "flex flex-wrap items-center gap-2 border-b px-4 py-2 text-sm",
        status.state === "disconnected" ? "border-danger/30 bg-danger/10" : "border-line bg-raised",
      )}
    >
      <span className="min-w-0 flex-1 break-words">{message}</span>
      {server === null ? (
        <Button size="sm" variant="primary" onClick={() => setDialog("add")}>
          Add server
        </Button>
      ) : null}
      {server !== null && status.state === "disconnected" ? (
        <>
          <Button size="sm" icon="refresh" onClick={() => connection.retry()}>
            {stopped ? "Retry" : "Retry now"}
          </Button>
          {stopped && servers.needsToken(server.url) ? (
            <Button size="sm" onClick={() => setDialog("edit")}>
              Change token
            </Button>
          ) : null}
        </>
      ) : null}
      <ServerDialog
        open={dialog !== null}
        onClose={() => setDialog(null)}
        server={dialog === "edit" ? server : null}
      />
    </div>
  );
}
