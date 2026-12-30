// The checkouts of a project on several computers, on its settings page: each under its
// computer's name (this computer first) with its directory, its trust, and Remove, which
// forgets that checkout (`project/remove`; its files stay, and the server refuses while the
// checkout still has sessions).

import type { GroupMember, RepoGroup } from "@agentcode/client";
import type { ProjectId } from "@agentcode/protocol";
import { Button } from "../../common/components/Button";
import { ControlRow } from "../../common/components/ControlRow";
import { useAction } from "../../common/hooks/action";
import { useConnectionInfo } from "../../common/hooks/app";
import { useComputerName } from "../../common/run-on/run-on";
import { Exact } from "../../common/trust/ConfigPreview";
import { navigate, pathOf } from "../router";
import { ProjectSandbox } from "./ProjectSandbox";
import { ProjectTrust } from "./ProjectTrust";

export function ProjectCheckouts({
  group,
  projectId,
}: {
  readonly group: RepoGroup;
  /** The checkout the page was opened for. */
  readonly projectId: string;
}) {
  const name = useComputerName();
  return (
    <div className="flex flex-col gap-6">
      {group.members.map((m) => (
        <Checkout
          key={m.project.id}
          member={m}
          computer={name(m.machineId)}
          onRemoved={() => {
            // The page's own checkout is gone: the page stays, on another one.
            if (m.project.id !== projectId) return;
            const other = group.members.find((o) => o.project.id !== projectId);
            if (other !== undefined) navigate(pathOf("p", other.project.id, "settings"));
          }}
        />
      ))}
    </div>
  );
}

function Checkout({
  member,
  computer,
  onRemoved,
}: {
  readonly member: GroupMember;
  readonly computer: string;
  readonly onRemoved: () => void;
}) {
  const info = useConnectionInfo();
  const canOperate = info?.scopes.includes("operate") ?? false;
  const remove = useAction();
  const { project } = member;
  return (
    <section
      aria-label={computer}
      className="flex flex-col gap-3 border-t border-line pt-4"
      data-testid="project-checkout"
      data-project-id={project.id}
    >
      <div className="flex flex-wrap items-center gap-2">
        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
          <h2 className="text-sm font-semibold">{computer}</h2>
          <Exact text={project.root} className="text-xs text-muted" />
        </div>
        {canOperate ? (
          <ControlRow id={`${project.id}:remove`}>
            <Button
              size="sm"
              aria-label={`Remove the checkout on ${computer}`}
              aria-disabled={remove.busy || undefined}
              onClick={() => {
                if (info === null || remove.busy) return;
                void remove
                  .run(() => info.call("project/remove", { project_id: project.id as ProjectId }))
                  .then((ok) => {
                    if (ok) onRemoved();
                  });
              }}
            >
              {remove.busy ? "Removing…" : "Remove"}
            </Button>
          </ControlRow>
        ) : null}
      </div>
      {remove.error !== null ? (
        <p role="alert" className="text-sm text-danger">
          {remove.error}
        </p>
      ) : null}
      <ProjectSandbox project={project} />
      <ProjectTrust project={project} rowPrefix={`${project.id}:`} />
    </section>
  );
}
