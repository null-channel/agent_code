// The trust dialog, opened from anywhere (the sidebar marker, a banner, an error), and what
// this page has seen happen to projects' trust while it was open.
//
// `TrustProvider` is mounted once by the app, inside the server feed. It watches the
// projects in the feed: a project that was trusted and is not any more (revoked here,
// revoked elsewhere, or withdrawn by the server) is remembered for as long as the page is
// open, so the places showing it can say so in place.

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
import { useServerView } from "../hooks/app";
import { TrustDialog } from "./TrustDialog";

/** How a project stopped being trusted while the page was open. */
export type TrustLoss = "here" | "elsewhere";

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
}

const NO_TRUST: TrustApi = {
  openTrust: () => {},
  lost: new Map(),
  revokingHere: () => () => {},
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

  useEffect(() => {
    const before = previous.current;
    const now = new Map<string, boolean>();
    const changes: [string, TrustLoss | null][] = [];
    for (const p of view.projects) {
      const trusted = p.trusted === true;
      now.set(p.id, trusted);
      if (before.get(p.id) === true && !trusted) {
        changes.push([p.id, here.current.has(p.id) ? "here" : "elsewhere"]);
        here.current.delete(p.id);
      } else if (trusted) {
        changes.push([p.id, null]);
      }
    }
    previous.current = now;
    setLost((current) => {
      let next: Map<string, TrustLoss> | null = null;
      for (const [id, loss] of changes) {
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
    () => ({ openTrust, lost, revokingHere }),
    [openTrust, lost, revokingHere],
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
