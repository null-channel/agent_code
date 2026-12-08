// Settings, Projects: every project with its trust. A project with configuration of its own
// that is not trusted offers the trust dialog; a trusted one shows the agents loaded from it
// and offers revoking trust, after asking. Each links to its page for the full picture.
// Projects are archived here too, and the archived ones are listed in a section of their
// own with "Unarchive": this is where an archived project is found again. With the Vim keys
// each control is a row (`rows.tsx`).

import { groupOfProject, machineById } from "@agentcode/client";
import type { Project } from "@agentcode/protocol";
import { useRef } from "react";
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
  useAction,
  useConnectionInfo,
  useFocusRescue,
  useProjectAgents,
  useServerView,
  useTrust,
} from "../../common";
import type { SettingsPageProps } from "../../extensions/types";
import { ControlRow, useControlRows } from "./rows";

export function ProjectsPage({ connection }: SettingsPageProps) {
  useControlRows();
  const view = useServerView();
  const page = useRef<HTMLDivElement | null>(null);
  // A project archived or unarchived moves to the other list: its new button takes the focus.
  const moved = useRef<string | null>(null);
  const rescue = useFocusRescue<HTMLDivElement>(() => {
    const id = moved.current;
    const rows = Array.from(page.current?.querySelectorAll<HTMLElement>("[data-project-id]") ?? []);
    const row = rows.find((r) => r.dataset.projectId === id) ?? rows[0];
    row?.querySelector<HTMLElement>("[data-archive-toggle]")?.focus();
  });
  if (connection === null) return <p className="text-sm text-muted">Not connected.</p>;
  const active = view.projects.filter((p) => p.archived !== true);
  const archived = view.projects.filter((p) => p.archived === true);
  const onToggled = (id: string) => {
    moved.current = id;
  };
  return (
    <div
      ref={(el) => {
        page.current = el;
        rescue(el);
      }}
      className="flex flex-col gap-3"
    >
      <p className="text-sm text-muted">
        A project's own configuration (<code>.agentcode/config.toml</code> and{" "}
        <code>.agentcode/agents/*.md</code> at its root) can define agents, the commands the server
        runs for them and MCP servers. The server ignores it until you trust the project after
        reviewing what it would load.
      </p>
      {active.length === 0 ? <p className="text-sm text-muted">No projects.</p> : null}
      <ul className="flex flex-col gap-3">
        {active.map((p) => (
          <ProjectRow key={p.id} project={p} onToggled={onToggled} />
        ))}
      </ul>
      {archived.length > 0 ? (
        <section aria-label="Archived projects" className="mt-3 flex flex-col gap-3">
          <h2 className="text-sm font-semibold">Archived projects ({archived.length})</h2>
          <p className="text-sm text-muted">
            Left out of the sidebar, with their sessions, and out of the projects to start a session
            in. Nothing is deleted. Adding the same directory again, or starting a session in it,
            unarchives a project too.
          </p>
          <ul className="flex flex-col gap-3">
            {archived.map((p) => (
              <ProjectRow key={p.id} project={p} onToggled={onToggled} />
            ))}
          </ul>
        </section>
      ) : null}
    </div>
  );
}

function status(project: Project): string {
  if (project.trusted === true) return "Trusted";
  if (needsTrust(project)) return "Not trusted";
  return "Nothing to trust";
}

function ProjectRow({
  project,
  onToggled,
}: {
  readonly project: Project;
  readonly onToggled: (id: string) => void;
}) {
  const { openTrust, lost } = useTrust();
  const info = useConnectionInfo();
  const view = useServerView();
  const action = useAction();
  const how = lost.get(project.id);
  const archived = project.archived === true;
  const canOperate = info?.scopes.includes("operate") ?? false;
  // A project on another computer says which; one on this computer says nothing.
  const computer =
    project.machine_id === undefined
      ? null
      : (machineById(view, project.machine_id)?.name ?? project.machine_id);
  const toggle = () => {
    // Not disabled while the call is out (a disabled button drops the focus).
    if (info === null || action.busy) return;
    onToggled(project.id);
    // A repository's checkouts are one project in the sidebar: they are archived together.
    const members = groupOfProject(view, project.id)?.members.map((m) => m.project) ?? [project];
    const changing = members.filter((p) => (p.archived === true) === archived);
    void action.run(() =>
      Promise.all(
        changing.map((p) => info.call("project/update", { project_id: p.id, archived: !archived })),
      ),
    );
  };
  return (
    <li
      className="flex flex-col gap-2 rounded-md border border-line p-3"
      data-project-id={project.id}
    >
      <div className="flex flex-wrap items-center gap-2">
        <div className="flex min-w-0 flex-1 flex-col">
          <ControlRow id={`${project.id}:page`} className="self-start">
            <Link
              to={pathOf("p", project.id, "settings")}
              className="text-sm font-semibold hover:underline"
            >
              <Revealed exact breaks text={project.name} />
            </Link>
          </ControlRow>
          <Exact text={project.root} className="text-muted" />
          {computer !== null ? (
            <span className="text-xs text-muted" data-testid="project-computer">
              {computer}
            </span>
          ) : null}
        </div>
        <span className="text-xs text-muted" data-testid="project-trust-status">
          {status(project)}
        </span>
        {needsTrust(project) ? (
          <ControlRow id={`${project.id}:trust`}>
            <Button size="sm" icon="shield" onClick={() => openTrust(project.id)}>
              Review and trust…
            </Button>
          </ControlRow>
        ) : null}
        {project.trusted === true ? (
          <ControlRow id={`${project.id}:revoke`}>
            <RevokeTrustButton project={project} />
          </ControlRow>
        ) : null}
        {canOperate ? (
          <ControlRow id={`${project.id}:archive`}>
            <Button
              size="sm"
              icon="archive"
              data-archive-toggle=""
              aria-disabled={action.busy || undefined}
              onClick={toggle}
            >
              {archived
                ? action.busy
                  ? "Unarchiving…"
                  : "Unarchive"
                : action.busy
                  ? "Archiving…"
                  : "Archive"}
            </Button>
          </ControlRow>
        ) : null}
      </div>
      {action.error !== null ? (
        <p role="alert" className="text-xs text-danger">
          {action.error}
        </p>
      ) : null}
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
