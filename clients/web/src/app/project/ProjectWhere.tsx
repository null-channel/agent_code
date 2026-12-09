// Where a project is, under its name on its page. With one computer and one checkout: the
// directory, as it always was. Once the server has other computers, or the repository has
// several checkouts, each checkout is a line with its computer's name and its directory
// (this computer first), under the repository's address when there are several.

import type { RepoGroup } from "@agentcode/client";
import { useServerView } from "../../common/hooks/app";
import { memberOf, useComputerName } from "../../common/run-on/run-on";
import { Exact } from "../../common/trust/ConfigPreview";

export function ProjectWhere({
  group,
  projectId,
}: {
  readonly group: RepoGroup;
  /** The checkout the page was opened for. */
  readonly projectId: string;
}) {
  const view = useServerView();
  const name = useComputerName();
  const several = group.members.length > 1;
  if (!several && view.machines.length === 0) {
    return <Exact text={memberOf(group, projectId).project.root} className="text-muted" />;
  }
  const members = several ? group.members : [memberOf(group, projectId)];
  return (
    <>
      {several && group.remote !== null ? (
        <Exact text={group.remote.url} className="text-muted" />
      ) : null}
      <ul aria-label="Where this project is" className="flex flex-col gap-0.5">
        {members.map((m) => (
          <li
            key={m.project.id}
            className="flex min-w-0 flex-wrap items-baseline gap-x-2 text-xs text-muted"
            data-testid="project-where"
            data-machine-id={m.machineId ?? ""}
          >
            <span className="shrink-0 font-medium">{name(m.machineId)}</span>
            <Exact text={m.project.root} className="min-w-0" />
          </li>
        ))}
      </ul>
    </>
  );
}
