// The open session's own actions in its header: "Rename…" and "Archive" in a menu, as on its
// row in the sidebar. An archived session says so, with "Unarchive". Archiving the open
// session goes to its project's page.

import type { Session } from "@agentcode/protocol";
import { useRef, useState } from "react";
import { Button } from "../../common/components/Button";
import { Menu } from "../../common/components/Menu";
import { useAction } from "../../common/hooks/action";
import { useConnectionInfo } from "../../common/hooks/app";
import { useFocusRescue } from "../../common/hooks/focus";
import { Icon } from "../../common/icons/icons";
import { navigate, pathOf } from "../router";
import { RenameSessionDialog } from "./RenameSessionDialog";

export function SessionActions({ session }: { readonly session: Session }) {
  const info = useConnectionInfo();
  const [renaming, setRenaming] = useState(false);
  const action = useAction();
  const holder = useRef<HTMLDivElement | null>(null);
  // "Unarchive" goes once the session is back: the focus stays in the header, on its menu.
  const rescue = useFocusRescue<HTMLDivElement>(() => {
    holder.current?.querySelector<HTMLElement>("button")?.focus();
  });
  if (info === null || !info.scopes.includes("operate")) return null;
  const title = session.title ?? "Untitled session";

  // Not disabled while the call is out (a disabled button drops the focus): a second press
  // does nothing instead.
  const setArchived = (archived: boolean) => {
    if (action.busy) return;
    void action
      .run(() => info.call("session/update", { session_id: session.id, archived }))
      .then((ok) => {
        if (ok && archived) navigate(pathOf("p", session.project_id));
      });
  };

  return (
    <div
      ref={(el) => {
        holder.current = el;
        rescue(el);
      }}
      className="flex flex-wrap items-center gap-2"
    >
      {session.archived ? (
        <>
          <span
            className="inline-flex items-center gap-1 rounded-full border border-line px-2 py-0.5 text-xs text-muted"
            data-testid="session-archived"
          >
            <Icon name="archive" size={12} />
            Archived
          </span>
          <Button
            size="sm"
            aria-disabled={action.busy || undefined}
            onClick={() => setArchived(false)}
          >
            {action.busy ? "Unarchiving…" : "Unarchive"}
          </Button>
        </>
      ) : null}
      <Menu
        label={<Icon name="more" />}
        ariaLabel={`More actions for ${title}`}
        align="end"
        triggerClassName="inline-flex h-7 w-7 items-center justify-center rounded-md text-muted hover:bg-raised hover:text-fg focus-visible:outline-2 focus-visible:outline-accent"
        items={[
          { id: "rename", label: "Rename…", icon: "edit", onSelect: () => setRenaming(true) },
          ...(session.archived
            ? []
            : [
                {
                  id: "archive",
                  label: "Archive",
                  icon: "archive" as const,
                  disabled: action.busy,
                  onSelect: () => setArchived(true),
                },
              ]),
        ]}
      />
      {action.error !== null ? (
        <p role="alert" className="basis-full text-xs text-danger">
          {action.error}
        </p>
      ) : null}
      <RenameSessionDialog
        open={renaming}
        onClose={() => setRenaming(false)}
        sessionId={session.id}
        title={session.title}
      />
    </div>
  );
}
