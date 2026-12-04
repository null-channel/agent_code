// Rearranging the projects (`project/reorder`), without the sidebar jumping back and forth.
//
// The server answers with every project in its new order, and also sends one
// `project.changed` per project whose position changed. Applied one at a time, those events
// would pass through orders that are neither the old nor the new one. So the order asked
// for is shown at once and held until the call settles; by then the client has applied the
// answer to the server store (all positions together), and the store's order is shown again.
// Events for the same change then move nothing. On a failure the store's order (the old
// one) comes back and the failure is shown next to the project that was moved.

import type { Project, ProjectId } from "@agentcode/protocol";
import { useCallback, useMemo, useRef, useState } from "react";
import { actionErrorMessage } from "../../common/hooks/action";
import { useConnectionInfo } from "../../common/hooks/app";

export interface OrderError {
  readonly projectId: string;
  readonly text: string;
}

export interface ProjectOrder {
  /** The projects in the order to show: the order asked for while a move is out. */
  readonly projects: readonly Project[];
  /** Asks for `ids` (the shown projects) in this order; `projectId` is the one moved. */
  readonly reorder: (ids: readonly string[], projectId: string) => void;
  readonly error: OrderError | null;
  readonly clearError: () => void;
}

/** `projects` with those in `order` first, in that order, then the rest as they were. */
export function arrange(projects: readonly Project[], order: readonly string[]): Project[] {
  const byId = new Map(projects.map((p) => [p.id as string, p]));
  const out: Project[] = [];
  for (const id of order) {
    const p = byId.get(id);
    if (p === undefined) continue;
    out.push(p);
    byId.delete(id);
  }
  for (const p of projects) if (byId.has(p.id)) out.push(p);
  return out;
}

/** `ids` with the item at `from` moved to the gap before index `gap` (0 to length). */
export function moveTo(ids: readonly string[], from: number, gap: number): string[] | null {
  if (from < 0 || from >= ids.length || gap < 0 || gap > ids.length) return null;
  if (gap === from || gap === from + 1) return null;
  const out = ids.slice();
  const [moved] = out.splice(from, 1);
  if (moved === undefined) return null;
  out.splice(gap > from ? gap - 1 : gap, 0, moved);
  return out;
}

export function useProjectOrder(projects: readonly Project[]): ProjectOrder {
  const info = useConnectionInfo();
  const call = info?.call;
  const [pending, setPending] = useState<readonly string[] | null>(null);
  const [error, setError] = useState<OrderError | null>(null);
  // Only the latest move's end restores the store's order: an earlier one settling must not
  // undo a later one still out.
  const latest = useRef(0);

  const reorder = useCallback(
    (ids: readonly string[], projectId: string) => {
      if (call === undefined) return;
      const n = ++latest.current;
      setPending(ids);
      setError(null);
      call("project/reorder", { project_ids: ids as ProjectId[] }).then(
        () => {
          if (n === latest.current) setPending(null);
        },
        (e: unknown) => {
          if (n !== latest.current) return;
          setPending(null);
          setError({ projectId, text: actionErrorMessage(e) });
        },
      );
    },
    [call],
  );

  const shown = useMemo(
    () => (pending === null ? projects : arrange(projects, pending)),
    [projects, pending],
  );
  const clearError = useCallback(() => setError(null), []);
  return { projects: shown, reorder, error, clearError };
}
