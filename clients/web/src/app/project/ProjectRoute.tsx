// A project's page (`#/p/<project id>`): its trust, what is loaded from its own
// configuration when it is trusted (the files as they are now, read again whenever the
// project changes, and the agents this project sees), revoking trust after asking, and its
// sessions. When trust is lost while the page is open, it says why. It archives the project
// or, for an archived one, says so with "Unarchive", and lists the archived sessions.

import type { Project, ProjectConfigResult, ProjectId } from "@agentcode/protocol";
import { useEffect, useState } from "react";
import { Button } from "../../common/components/Button";
import { Link } from "../../common/components/Link";
import { useConnectionInfo, useServerView } from "../../common/hooks/app";
import { Icon } from "../../common/icons/icons";
import { Revealed } from "../../common/text/Revealed";
import { useProjectAgents } from "../../common/trust/agents";
import { ConfigPreview, Exact } from "../../common/trust/ConfigPreview";
import { useTrust } from "../../common/trust/context";
import {
  lostText,
  OriginBadge,
  RevokeTrustButton,
  reviewLabel,
} from "../../common/trust/TrustBanner";
import { errorMessage, needsTrust } from "../../common/trust/trust";
import { pathOf } from "../router";
import { ArchivedSessions, ProjectArchive } from "./ProjectArchive";

export function ProjectRoute({ projectId }: { readonly projectId: string }) {
  const view = useServerView();
  const project = view.projects.find((p) => p.id === projectId);

  useEffect(() => {
    const previous = document.title;
    document.title = `${project?.name ?? "Project"} · agentcode`;
    return () => {
      document.title = previous;
    };
  }, [project?.name]);

  if (project === undefined) {
    return (
      <div className="p-6">
        <h1 className="text-lg font-semibold">Project</h1>
        <p className="mt-1 text-sm text-muted">
          {view.sync === "synced" ? "This project is not in the server's list." : "Loading…"}
        </p>
      </div>
    );
  }
  return <ProjectPage project={project} />;
}

function ProjectPage({ project }: { readonly project: Project }) {
  const view = useServerView();
  const sessions = (view.sessionsByProject[project.id] ?? []).filter((s) => !s.archived);
  return (
    <div className="flex flex-col">
      <div className="flex flex-col gap-6 p-4 md:p-6">
        <header className="flex flex-col gap-1">
          <h1 className="flex items-center gap-2 text-lg font-semibold">
            <Icon name="folder" />
            <span className="min-w-0 break-words">
              <Revealed exact breaks text={project.name} />
            </span>
          </h1>
          <Exact text={project.root} className="text-muted" />
        </header>
        <ProjectArchive projectId={project.id} archived={project.archived === true} />
        <ProjectTrust project={project} />
        <section aria-label="Sessions" className="flex flex-col gap-2">
          <h2 className="text-sm font-semibold">Sessions ({sessions.length})</h2>
          {sessions.length === 0 ? (
            <p className="text-sm text-muted">No sessions.</p>
          ) : (
            <ul className="flex flex-col gap-1">
              {sessions.map((s) => (
                <li key={s.id}>
                  <Link to={pathOf("s", s.id)} className="text-sm text-accent hover:underline">
                    {s.title ?? "Untitled session"}
                  </Link>
                </li>
              ))}
            </ul>
          )}
        </section>
        <ArchivedSessions projectId={project.id} />
      </div>
    </div>
  );
}

/** The project's trust and, when trusted, what is loaded from it. */
export function ProjectTrust({ project }: { readonly project: Project }) {
  const { openTrust, lost } = useTrust();
  const how = lost.get(project.id);
  if (project.trusted === true) {
    return (
      <section aria-label="Trust" className="flex flex-col gap-3" data-testid="project-trust">
        <div className="flex flex-wrap items-center gap-2">
          <p className="flex min-w-60 flex-1 items-start gap-1.5 text-sm">
            <Icon name="shield" className="mt-0.5 shrink-0 text-ok" />
            <span>
              Trusted: the server loads this project's own configuration (<code>.agentcode/</code>)
              for its sessions.
            </span>
          </p>
          <RevokeTrustButton project={project} />
        </div>
        <Loaded project={project} />
      </section>
    );
  }
  return (
    <section aria-label="Trust" className="flex flex-col gap-2" data-testid="project-trust">
      {how !== undefined ? (
        <p
          role="status"
          className={how === "here" ? "text-sm text-muted" : "text-sm text-warn"}
          data-testid="project-trust-lost"
          data-trust-lost={how}
        >
          {lostText(how)}
        </p>
      ) : null}
      {needsTrust(project) ? (
        <div className="flex flex-wrap items-center gap-2">
          <p className="min-w-60 flex-1 text-sm">
            Not trusted: this project has its own configuration (<code>.agentcode/</code>), which
            the server ignores until you trust the project.
          </p>
          <Button icon="shield" onClick={() => openTrust(project.id)}>
            {reviewLabel(how)}
          </Button>
        </div>
      ) : (
        <p className="text-sm text-muted">
          Not trusted. This project has no configuration of its own (<code>.agentcode/</code>), so
          there is nothing to trust.
        </p>
      )}
    </section>
  );
}

/** What a trusted project loads: its files as they are now, and the agents it sees. */
function Loaded({ project }: { readonly project: Project }) {
  const info = useConnectionInfo();
  const call = info?.call;
  const [preview, setPreview] = useState<ProjectConfigResult | null>(null);
  const [error, setError] = useState<string | null>(null);
  const { agents, error: agentsError } = useProjectAgents(project.id);
  // Read again whenever the project changes: a new project from the feed, or any
  // `project.changed` event for it (its files may have changed with nothing else).
  const revision = useTrust().changes.get(project.id) ?? 0;

  useEffect(() => {
    void project;
    void revision;
    if (call === undefined) return;
    let live = true;
    call("project/config", { project_id: project.id as ProjectId }).then(
      (r) => {
        if (!live) return;
        setPreview(r);
        setError(null);
      },
      (err: unknown) => {
        if (live) setError(errorMessage(err));
      },
    );
    return () => {
      live = false;
    };
  }, [call, project, revision]);

  return (
    <div className="flex flex-col gap-4">
      <section aria-label="Agents in this project" className="flex flex-col gap-2">
        <h2 className="text-sm font-semibold">Agents in this project</h2>
        {agentsError !== null ? (
          <p role="alert" className="text-sm text-danger">
            {agentsError}
          </p>
        ) : agents === null ? (
          <p role="status" className="text-sm text-muted">
            Loading…
          </p>
        ) : (
          <ul className="flex flex-col gap-1">
            {agents.map((a) => (
              <li key={a.id} className="flex flex-wrap items-center gap-2 text-sm">
                <Revealed exact breaks text={a.name} />
                <Exact text={a.id} className="text-muted" />
                <OriginBadge origin={a.origin} />
              </li>
            ))}
          </ul>
        )}
      </section>
      <section aria-label="Loaded from this project" className="flex flex-col gap-2">
        <h2 className="text-sm font-semibold">Loaded from this project's files</h2>
        <p className="text-xs text-muted">As the files are now.</p>
        {error !== null ? (
          <p role="alert" className="text-sm text-danger">
            {error}
          </p>
        ) : preview === null ? (
          <p role="status" className="text-sm text-muted">
            Loading…
          </p>
        ) : (
          <ConfigPreview preview={preview} loaded />
        )}
      </section>
    </div>
  );
}
