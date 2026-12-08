// The main area when no session is open: what to do next, and the sessions waiting for an
// answer.

import { useState } from "react";
import { Button } from "../../common/components/Button";
import { Link } from "../../common/components/Link";
import { StatusDot } from "../../common/components/StatusBadge";
import { useApp, useConnectionInfo, useServerView, useStore } from "../../common/hooks/app";
import { ServerDialog } from "../connection/ServerDialog";
import { pathOf } from "../router";
import { AddProjectDialog } from "../sidebar/AddProjectDialog";
import { NewSessionDialog } from "../sidebar/NewSessionDialog";

export function EmptyState() {
  const { servers } = useApp();
  const state = useStore(servers);
  const info = useConnectionInfo();
  const view = useServerView();
  const [dialog, setDialog] = useState<"server" | "session" | "project" | null>(null);
  const waiting = view.sessions.filter((s) => s.status === "waiting" && !s.archived);

  let body: React.ReactNode;
  if (state.servers.length === 0) {
    body = (
      <>
        <p className="text-sm text-muted">
          Connect to an agentcode server to see your projects and sessions.
        </p>
        <Button variant="primary" icon="plus" onClick={() => setDialog("server")}>
          Add server
        </Button>
      </>
    );
  } else if (info === null) {
    body = <p className="text-sm text-muted">Waiting for the server…</p>;
  } else if (view.projects.every((p) => p.archived === true) && view.sync === "synced") {
    // No projects, or only archived ones: adding a directory again brings one back.
    body = (
      <>
        <p className="text-sm text-muted">
          {info.server.capabilities.projects?.create === true
            ? "Add a project: a name, a repository or a directory."
            : "Add a project: a directory on the server's machine."}
        </p>
        <Button variant="primary" icon="folder" onClick={() => setDialog("project")}>
          Add project
        </Button>
      </>
    );
  } else {
    body = (
      <>
        <p className="text-sm text-muted">Open a session from the sidebar, or start a new one.</p>
        <Button variant="primary" icon="plus" onClick={() => setDialog("session")}>
          New session
        </Button>
      </>
    );
  }

  return (
    <div className="mx-auto flex max-w-lg flex-col items-center gap-4 px-6 py-16 text-center">
      <h1 className="text-xl font-semibold">agentcode</h1>
      {body}
      {waiting.length > 0 ? (
        <section className="mt-6 w-full text-left" aria-label="Waiting for you">
          <h2 className="mb-2 text-sm font-semibold">Waiting for you</h2>
          <ul className="flex flex-col gap-1">
            {waiting.map((s) => (
              <li key={s.id}>
                <Link
                  to={pathOf("s", s.id)}
                  className="flex items-center gap-2 rounded-md border border-line px-3 py-2 text-sm hover:bg-raised"
                >
                  <StatusDot status={s.status} />
                  {s.title ?? "Untitled session"}
                </Link>
              </li>
            ))}
          </ul>
        </section>
      ) : null}
      <ServerDialog open={dialog === "server"} onClose={() => setDialog(null)} />
      <NewSessionDialog open={dialog === "session"} onClose={() => setDialog(null)} />
      <AddProjectDialog open={dialog === "project"} onClose={() => setDialog(null)} />
    </div>
  );
}
