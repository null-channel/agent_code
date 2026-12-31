import type { SessionId } from "@agentcode/protocol";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { HostContext } from "../common/host";
import { Icon } from "../common/icons/icons";
import "./mobile.css";
import { Actions, type Panel } from "./Actions";
import { watchAgents } from "./alerts";
import { Chat } from "./chat/Chat";
import type { Active, MobileConnection } from "./connection";
import { Connect } from "./screens/Connect";
import { Inbox } from "./screens/Inbox";

export function MobileApp({
  connection,
  alerts,
}: {
  connection: MobileConnection;
  alerts?: MessagePort | undefined;
}) {
  const { active, busy, address, error, storageWarning, resuming, forgetting } =
    useSyncExternalStore(connection.subscribe, connection.getSnapshot);
  useEffect(() => {
    const cancel = (event: Event) => {
      if (!busy || resuming) return;
      event.preventDefault();
      connection.disconnect();
    };
    window.addEventListener("mobileback", cancel);
    return () => window.removeEventListener("mobileback", cancel);
  }, [connection, busy, resuming]);

  return (
    <main className="mobile-shell">
      {storageWarning && (
        <div role="alert" className="mobile-confirm">
          {storageWarning}
        </div>
      )}
      {active ? (
        <Workspace active={active} alerts={alerts} disconnect={() => connection.disconnect()} />
      ) : forgetting ? (
        <p role="status" className="mobile-resume">
          Removing saved login…
        </p>
      ) : resuming ? (
        <section className="mobile-resume">
          <h1>Agentcode</h1>
          <p role="status">{error ?? "Restoring your login…"}</p>
          {!busy && (
            <button className="mobile-connect-submit" type="button" onClick={connection.restore}>
              Retry
            </button>
          )}
          <button type="button" className="mobile-forget" onClick={() => connection.disconnect()}>
            Forget saved login
          </button>
        </section>
      ) : (
        <Connect
          canRemember={connection.canRemember}
          onConnect={connection.connect}
          busy={busy}
          error={error}
          onCancel={() => connection.disconnect()}
          initialAddress={
            address ||
            document.querySelector<HTMLMetaElement>('meta[name="agentcode-dev-server"]')?.content ||
            ""
          }
        />
      )}
    </main>
  );
}

function Workspace({
  active,
  alerts,
  disconnect,
}: {
  active: Active;
  alerts: MessagePort | undefined;
  disconnect: () => void;
}) {
  const { client, server, info, online } = active;
  const view = useSyncExternalStore(server.subscribe, server.getSnapshot);
  const [chat, open] = useState<SessionId | null>(null);
  const [confirm, setConfirm] = useState(false);
  const [monitoring, setMonitoring] = useState(false);
  const [panel, show] = useState<Panel | null>(null);
  const [generation, setGeneration] = useState(0);
  const link = useRef<HTMLDialogElement>(null);
  const [destination, setDestination] = useState("");
  const writable = info.scopes.includes("operate");
  const synced = online && view.sync === "synced";
  const sync = () => {
    if (!synced) return;
    // The phone owns one feed reference. Restarting it reuses its store and
    // fetches all pages, replaying events that arrive while loading.
    client.releaseServer();
    client.server();
    setGeneration((value) => value + 1);
  };
  const selected = view.sessions.find((session) => session.id === chat);
  const title = chat ? selected?.title?.trim() || "Untitled chat" : info.server.name;

  useEffect(() => {
    if (!alerts) return;
    let stop: (() => void) | undefined;
    alerts.onmessage = ({ data }) => {
      if (data === "on" || data === "off") {
        setMonitoring(data === "on");
        if (data === "on") {
          stop ??= watchAgents(client, server, (alert) =>
            alerts.postMessage(JSON.stringify(alert)),
          );
        } else {
          stop?.();
          stop = undefined;
        }
      } else if (typeof data === "string" && data.startsWith("open:")) {
        const session = server.getSnapshot().sessions.find((s) => s.id === data.slice(5));
        if (!session || session.archived) return;
        link.current?.close();
        show(null);
        setConfirm(false);
        open(session.id);
      }
    };
    alerts.postMessage("connect");
    return () => {
      stop?.();
      alerts.onmessage = null;
      alerts.postMessage("disconnect");
    };
  }, [alerts, client, server]);

  useEffect(() => {
    const back = (event: Event) => {
      if (panel) {
        event.preventDefault();
        show(null);
        return;
      }
      if (!confirm && !chat) return;
      event.preventDefault();
      if (link.current?.open) link.current.close();
      else if (confirm) setConfirm(false);
      else open(null);
    };
    window.addEventListener("mobileback", back);
    return () => window.removeEventListener("mobileback", back);
  }, [chat, confirm, panel]);

  return (
    <>
      <header className="mobile-topbar">
        {chat ? (
          <button type="button" onClick={() => open(null)} aria-label="Back to chats">
            <Icon name="back" size={22} />
          </button>
        ) : (
          <Icon name="server" size={21} />
        )}
        <div className="mobile-identity">
          <strong dir="auto">{title}</strong>
          <span role="status" data-offline={!online}>
            {online
              ? synced
                ? chat
                  ? info.server.name
                  : "Connected"
                : "Syncing…"
              : "Reconnecting…"}
            {writable ? "" : " · Read only"}
          </span>
        </div>
        {!chat && alerts && (
          <button
            type="button"
            aria-label="Agent alerts"
            aria-pressed={monitoring}
            onClick={() => alerts.postMessage("settings")}
          >
            Alerts
          </button>
        )}
        <button type="button" aria-label="Sync chats" onClick={sync} disabled={!synced}>
          <Icon name="refresh" size={19} />
        </button>
        {!chat && (
          <button
            type="button"
            onClick={() => setConfirm((shown) => !shown)}
            aria-expanded={confirm}
          >
            {confirm ? "Cancel" : "Disconnect"}
          </button>
        )}
      </header>
      {panel && (
        <Actions
          key={typeof panel === "string" ? panel : "finish"}
          panel={panel}
          active={active}
          view={view}
          session={selected}
          show={show}
          open={open}
        />
      )}
      {chat && (
        <nav className="mobile-tools" aria-label="Session actions">
          <button type="button" disabled={!selected || !synced} onClick={() => show("review")}>
            <Icon name="edit" size={16} />
            Review changes
          </button>
          <button type="button" disabled={!selected || !synced} onClick={() => show("workflows")}>
            <Icon name="execute" size={16} />
            Workflows
          </button>
        </nav>
      )}
      {confirm && (
        <section className="mobile-confirm">
          <p>Disconnecting clears drafts and credentials on this device. Remote work continues.</p>
          <button type="button" onClick={disconnect}>
            Disconnect now
          </button>
        </section>
      )}
      <div className="mobile-inbox-container" hidden={chat !== null}>
        <Inbox
          view={view}
          onNew={writable && synced ? () => show("new") : undefined}
          onOpen={(id) => {
            setConfirm(false);
            open(id);
          }}
        />
      </div>
      {chat && (
        <HostContext.Provider
          value={{
            openLink: ({ url }) => {
              setDestination(url);
              link.current?.showModal();
            },
          }}
        >
          <Chat
            key={chat}
            generation={generation}
            client={client}
            sessionId={chat}
            online={online && view.sync === "synced"}
            canOperate={writable}
          />
          <dialog
            ref={link}
            className="mobile-link"
            aria-label="External link"
            onClose={() => setDestination("")}
          >
            <strong>External link</strong>
            <p>To visit this address, copy it into a browser you trust.</p>
            <code dir="ltr">{destination}</code>
            <button type="button" onClick={() => link.current?.close()}>
              Close
            </button>
          </dialog>
        </HostContext.Provider>
      )}
    </>
  );
}
