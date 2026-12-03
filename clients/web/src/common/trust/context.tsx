// The trust dialog, opened from anywhere (the sidebar marker, a banner, an error), and what
// this page has seen happen to projects' trust while it was open.
//
// `TrustProvider` is mounted once by the app, inside the server feed. It watches the
// projects in the feed: a project that was trusted and is not any more (revoked here,
// revoked elsewhere, or withdrawn by the server) is remembered for as long as the page is
// open, so the places showing it can say so in place, with why: the `reason` of the
// `project.changed` event that took the trust away (read from the client's notifications,
// which arrive before the feed applies them). It also counts the `project.changed` events
// seen for each project, so views of a project's files can read them again.

import type { ProjectId } from "@agentcode/protocol";
import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useConnectionInfo, useServerView } from "../hooks/app";
import { TrustDialog } from "./TrustDialog";

/**
 * How a project stopped being trusted while the page was open: revoked from this page
 * (`here`), revoked by a person elsewhere (`revoked`), withdrawn by the server because a
 * turn changed the project's own configuration (`suspended`) or because a turn was cut
 * off before the server could check (`suspended_unchecked`), or for a reason the server did
 * not give or this version does not know (`elsewhere`).
 */
export type TrustLoss = "here" | "revoked" | "suspended" | "suspended_unchecked" | "elsewhere";

/** The loss for a `project.changed` reason; anything unknown or absent is `elsewhere`. */
export function lossOf(reason: string | undefined): TrustLoss {
  if (reason === "untrusted") return "revoked";
  if (reason === "suspended" || reason === "suspended_unchecked") return reason;
  return "elsewhere";
}

export interface TrustApi {
  /** Opens the trust dialog for a project. */
  readonly openTrust: (projectId: string) => void;
  /** Projects that stopped being trusted while this page was open, and how. */
  readonly lost: ReadonlyMap<string, TrustLoss>;
  /**
   * Called just before this page revokes trust, so the change is not reported as made
   * elsewhere. Returns a function that takes it back (when the call fails).
   */
  readonly revokingHere: (projectId: string) => () => void;
  /** How many `project.changed` events this page has seen for each project. */
  readonly changes: ReadonlyMap<string, number>;
}

const NO_TRUST: TrustApi = {
  openTrust: () => {},
  lost: new Map(),
  revokingHere: () => () => {},
  changes: new Map(),
};

const TrustContext = createContext<TrustApi>(NO_TRUST);

/** The trust dialog and what the page saw of trust changes. Outside the app, a no-op. */
export function useTrust(): TrustApi {
  return useContext(TrustContext);
}

export function TrustProvider({ children }: { readonly children: ReactNode }) {
  const view = useServerView();
  const [open, setOpen] = useState<string | null>(null);
  const [lost, setLost] = useState<ReadonlyMap<string, TrustLoss>>(() => new Map());
  const previous = useRef<Map<string, boolean>>(new Map());
  const here = useRef<Set<string>>(new Set());
  // The reason of the latest `project.changed` event for each project.
  const reasons = useRef<Map<string, string | undefined>>(new Map());
  const [changes, setChanges] = useState<ReadonlyMap<string, number>>(() => new Map());
  const client = useConnectionInfo()?.client;

  useEffect(() => {
    if (client === undefined) return;
    return client.onNotification((method, params) => {
      const id = projectChangedId(method, params);
      if (id === null) return;
      const reason = (params as { data: { reason?: unknown } }).data.reason;
      reasons.current.set(id, typeof reason === "string" ? reason : undefined);
      setChanges((current) => new Map(current).set(id, (current.get(id) ?? 0) + 1));
    });
  }, [client]);

  useEffect(() => {
    const before = previous.current;
    const now = new Map<string, boolean>();
    const updates: [string, TrustLoss | null][] = [];
    for (const p of view.projects) {
      const trusted = p.trusted === true;
      now.set(p.id, trusted);
      if (before.get(p.id) === true && !trusted) {
        updates.push([p.id, here.current.has(p.id) ? "here" : lossOf(reasons.current.get(p.id))]);
        here.current.delete(p.id);
      } else if (trusted) {
        updates.push([p.id, null]);
      }
    }
    previous.current = now;
    setLost((current) => {
      let next: Map<string, TrustLoss> | null = null;
      for (const [id, loss] of updates) {
        if (loss === null ? !current.has(id) : current.get(id) === loss) continue;
        next ??= new Map(current);
        if (loss === null) next.delete(id);
        else next.set(id, loss);
      }
      return next ?? current;
    });
  }, [view.projects]);

  const openTrust = useCallback((id: string) => setOpen(id), []);
  const revokingHere = useCallback((id: string) => {
    here.current.add(id);
    return () => {
      here.current.delete(id);
    };
  }, []);
  const api = useMemo<TrustApi>(
    () => ({ openTrust, lost, revokingHere, changes }),
    [openTrust, lost, revokingHere, changes],
  );

  return (
    <TrustContext.Provider value={api}>
      {children}
      {open !== null ? (
        <TrustDialog
          key={open}
          projectId={open as ProjectId}
          onClose={() => setOpen((cur) => (cur === open ? null : cur))}
        />
      ) : null}
    </TrustContext.Provider>
  );
}

/** The project id of a `project.changed` event notification; null for anything else. */
function projectChangedId(method: string, params: unknown): string | null {
  if (method !== "event" || params === null || typeof params !== "object") return null;
  const ev = params as { type?: unknown; data?: unknown };
  if (ev.type !== "project.changed" || ev.data === null || typeof ev.data !== "object") {
    return null;
  }
  const project = (ev.data as { project?: unknown }).project;
  if (project === null || typeof project !== "object") return null;
  const id = (project as { id?: unknown }).id;
  return typeof id === "string" ? id : null;
}
