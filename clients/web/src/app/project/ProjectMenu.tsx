// A project's `⋯` menu on its page: its settings, and archiving it (every checkout of it).

import type { RepoGroup } from "@agentcode/client";
import { Menu, type MenuItem } from "../../common/components/Menu";
import { useAction } from "../../common/hooks/action";
import { useConnectionInfo } from "../../common/hooks/app";
import { Icon } from "../../common/icons/icons";
import { navigate, pathOf } from "../router";
import { archiveAll } from "./ProjectArchive";

export function ProjectMenu({
  group,
  projectId,
  canOperate,
}: {
  readonly group: RepoGroup;
  /** The checkout the page was opened for: its settings page is the one opened. */
  readonly projectId: string;
  readonly canOperate: boolean;
}) {
  const info = useConnectionInfo();
  const archive = useAction();
  const items: (MenuItem | "separator")[] = [
    {
      id: "settings",
      label: "Project settings",
      icon: "settings",
      onSelect: () => navigate(pathOf("p", projectId, "settings")),
    },
  ];
  if (canOperate && !group.archived) {
    items.push("separator", {
      id: "archive",
      label: "Archive project",
      icon: "archive",
      disabled: archive.busy,
      onSelect: () => {
        if (info === null || archive.busy) return;
        void archive.run(() =>
          archiveAll(
            info.call,
            group.members.map((m) => m.project.id),
            true,
          ),
        );
      },
    });
  }
  return (
    <div className="flex shrink-0 flex-col items-end gap-1">
      <Menu
        label={<Icon name="more" />}
        ariaLabel={`More actions for ${group.name}`}
        align="end"
        triggerClassName="inline-flex h-8 w-8 items-center justify-center rounded-md text-muted hover:bg-raised hover:text-fg focus-visible:outline-2 focus-visible:outline-accent"
        items={items}
      />
      {archive.error !== null ? (
        <p role="alert" className="max-w-60 text-right text-xs text-danger">
          {archive.error}
        </p>
      ) : null}
    </div>
  );
}
