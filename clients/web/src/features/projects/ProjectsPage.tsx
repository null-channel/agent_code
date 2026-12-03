// Settings, Projects: every project with its trust. A project with configuration of its own
// that is not trusted offers the trust dialog; a trusted one shows the agents loaded from it
// and offers revoking trust, after asking. Each links to its page for the full picture.

import type { Project } from "@agentcode/protocol";
import {
  Button,
  Exact,
  Link,
  lostText,
  needsTrust,
  OriginBadge,
  pathOf,
  Revealed,
  RevokeTrustButton,
  useProjectAgents,
  useServerView,
  useTrust,
} from "../../common";
import type { SettingsPageProps } from "../../extensions/types";

export function ProjectsPage({ connection }: SettingsPageProps) {
  const view = useServerView();
  if (connection === null) return <p className="text-sm text-muted">Not connected.</p>;
  return (
    <div className="flex flex-col gap-3">
      <p className="text-sm text-muted">
        A project's own configuration (<code>.agentcode/config.toml</code> and{" "}
        <code>.agentcode/agents/*.md</code> at its root) can define agents, the commands the server
        runs for them and MCP servers. The server ignores it until you trust the project after
        reviewing what it would load.
      </p>
      {view.projects.length === 0 ? <p className="text-sm text-muted">No projects.</p> : null}
      <ul className="flex flex-col gap-3">
        {view.projects.map((p) => (
          <ProjectRow key={p.id} project={p} />
        ))}
      </ul>
    </div>
  );
}

function status(project: Project): string {
  if (project.trusted === true) return "Trusted";
  if (needsTrust(project)) return "Not trusted";
  return "Nothing to trust";
}

function ProjectRow({ project }: { readonly project: Project }) {
  const { openTrust, lost } = useTrust();
  const how = lost.get(project.id);
  return (
    <li
      className="flex flex-col gap-2 rounded-md border border-line p-3"
      data-project-id={project.id}
    >
      <div className="flex flex-wrap items-center gap-2">
        <div className="flex min-w-0 flex-1 flex-col">
          <Link to={pathOf("p", project.id)} className="text-sm font-semibold hover:underline">
            <Revealed exact breaks text={project.name} />
          </Link>
          <Exact text={project.root} className="text-muted" />
        </div>
        <span className="text-xs text-muted" data-testid="project-trust-status">
          {status(project)}
        </span>
        {needsTrust(project) ? (
          <Button size="sm" icon="shield" onClick={() => openTrust(project.id)}>
            Review and trust…
          </Button>
        ) : null}
        {project.trusted === true ? <RevokeTrustButton project={project} /> : null}
      </div>
      {how !== undefined && project.trusted !== true ? (
        <p role="status" className="text-xs text-warn">
          {lostText(how)}
        </p>
      ) : null}
      {project.trusted === true ? <ProjectAgentsLine projectId={project.id} /> : null}
    </li>
  );
}

/** The agents this trusted project defines, by their badges. */
function ProjectAgentsLine({ projectId }: { readonly projectId: string }) {
  const { agents, error } = useProjectAgents(projectId);
  if (error !== null) return <p className="text-xs text-danger">{error}</p>;
  if (agents === null) return <p className="text-xs text-muted">Loading its agents…</p>;
  const own = agents.filter((a) => a.origin === "project");
  if (own.length === 0) return <p className="text-xs text-muted">It defines no agents.</p>;
  return (
    <ul className="flex flex-wrap gap-2" aria-label="Agents loaded from this project">
      {own.map((a) => (
        <li key={a.id} className="flex items-center gap-1 text-xs">
          <Revealed exact breaks text={a.name} />
          <OriginBadge origin={a.origin} />
        </li>
      ))}
    </ul>
  );
}
