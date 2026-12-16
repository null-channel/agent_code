// A project's pages. `#/p/<project id>` starts a session in the project: a prompt box, the
// agent, and the project's sessions (ProjectStart). `#/p/<project id>/settings` holds what
// can be set or looked up about the project (ProjectSettings). A project is its repository:
// the id of any checkout of it opens the same pages, with every checkout's sessions.

import { groupOfProject } from "@agentcode/client";
import type { ProjectId } from "@agentcode/protocol";
import { useEffect } from "react";
import { useConnectionInfo, useServerView } from "../../common/hooks/app";
import { QUESTIONS } from "../../common/questions";
import { ProjectSettings } from "./ProjectSettings";
import { ProjectStart } from "./ProjectStart";
import { Questions } from "./Questions";

export function ProjectRoute({
  projectId,
  page,
}: {
  readonly projectId: string;
  /** `"settings"` for the settings; anything else is the page that starts a session. */
  readonly page?: string | undefined;
}) {
  const view = useServerView();
  const connection = useConnectionInfo();
  const group = groupOfProject(view, projectId as ProjectId);
  const settings = page === "settings";

  useEffect(() => {
    const previous = document.title;
    const name = projectId === QUESTIONS ? "Questions" : (group?.name ?? "Project");
    document.title = `${settings ? `${name} settings` : name} · agentcode`;
    return () => {
      document.title = previous;
    };
  }, [group?.name, settings, projectId]);

  if (projectId === QUESTIONS) return <Questions key={connection?.server.server.id} />;
  if (group === undefined) {
    return (
      <div className="p-6">
        <h1 className="text-lg font-semibold">Project</h1>
        <p className="mt-1 text-sm text-muted">
          {view.sync === "synced" ? "This project is not in the server's list." : "Loading…"}
        </p>
      </div>
    );
  }
  return settings ? (
    <ProjectSettings group={group} projectId={projectId} />
  ) : (
    <ProjectStart group={group} projectId={projectId} />
  );
}
