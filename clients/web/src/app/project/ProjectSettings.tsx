// A project's settings (`#/p/<project id>/settings`), reached from the project's menu: its
// trust, what is loaded from its own configuration when it is trusted (the files as they are
// now, read again whenever the project changes, and the agents this project sees), revoking
// trust after asking, archiving the project or, for an archived one, saying so with
// "Unarchive", and its archived sessions. When trust is lost while the page is open, it
// says why. What a project can be set to later belongs here too.
//
// A project with checkouts on several computers shows each checkout under its computer's
// name, this computer first: its directory, its trust, and Remove (ProjectCheckouts).
// Archiving acts on every checkout.

import type { RepoGroup } from "@agentcode/client";
import { ControlRow } from "../../common/components/ControlRow";
import { Link } from "../../common/components/Link";
import { paneAttrs } from "../../common/hooks/keys";
import { Icon } from "../../common/icons/icons";
import { Revealed } from "../../common/text/Revealed";
import { Exact } from "../../common/trust/ConfigPreview";
import { pathOf } from "../router";
import { ArchivedSessions, ProjectArchive } from "./ProjectArchive";
import { ProjectCheckouts } from "./ProjectCheckouts";
import { ProjectSandbox } from "./ProjectSandbox";
import { ProjectTrust } from "./ProjectTrust";

export function ProjectSettings({
  group,
  projectId,
}: {
  readonly group: RepoGroup;
  /** The checkout the page was opened for. */
  readonly projectId: string;
}) {
  const project = (group.members.find((m) => m.project.id === projectId) ?? group.primary).project;
  const ids = group.members.map((m) => m.project.id);
  const several = group.members.length > 1;
  return (
    <div
      className="mx-auto flex w-full max-w-3xl flex-col gap-6 p-4 md:p-6"
      {...paneAttrs("project-settings")}
    >
      <header className="flex flex-col gap-1">
        <h1 className="flex items-center gap-2 text-lg font-semibold">
          <Icon name="settings" />
          <span className="min-w-0 break-words">
            Settings of <Revealed exact breaks text={group.name} />
          </span>
        </h1>
        <Exact
          text={several && group.remote !== null ? group.remote.url : project.root}
          className="text-muted"
        />
        <ControlRow id="start" className="text-sm">
          <Link to={pathOf("p", project.id)} className="text-accent hover:underline">
            Start a session in this project
          </Link>
        </ControlRow>
      </header>
      {several ? (
        <ProjectCheckouts group={group} projectId={projectId} />
      ) : (
        <>
          <ProjectSandbox project={project} />
          <ProjectTrust project={project} />
        </>
      )}
      <ProjectArchive projectIds={ids} archived={group.archived} />
      <ArchivedSessions projectIds={ids} />
    </div>
  );
}
