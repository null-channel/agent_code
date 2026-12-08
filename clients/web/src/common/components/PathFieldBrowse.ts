// Asking the server which directories fit what has been typed (`project/browse`), for the
// directory field. It asks only while the field has the focus, after a short pause in typing
// (at once when asked to), never lets an older answer replace a newer one, and stops asking
// a connection that cannot answer: a server older than the method, or a read-only client.
// With a machine (`machine_id`) it lists that computer's directories, through this server.

import { isRpcError } from "@agentcode/client";
import type { DirectoryEntry, InitializeResult, MachineId } from "@agentcode/protocol";
import { useCallback, useEffect, useRef, useState } from "react";
import { useConnectionInfo } from "../hooks/app";
import { effectivePath, fitting, splitPath } from "./PathFieldText";

/** The pause in typing before asking. */
export const BROWSE_PAUSE_MS = 120;
/** The most entries asked for: the server's own maximum, so Tab rarely has to guess. */
export const BROWSE_LIMIT = 200;

/**
 * Per connection (by its handshake, so a reconnect to an upgraded server asks again), the
 * computers (`""` for the server's own) that do not know `project/browse` or do not let this
 * client use it.
 */
const cannotBrowse = new WeakMap<InitializeResult, Set<string>>();

function blocked(server: InitializeResult, machine: string): boolean {
  return cannotBrowse.get(server)?.has(machine) ?? false;
}

function block(server: InitializeResult, machine: string): void {
  const set = cannotBrowse.get(server) ?? new Set<string>();
  set.add(machine);
  cannotBrowse.set(server, set);
}

interface Answer {
  /** The computer asked (`""`: the server's own). */
  readonly machine: string;
  /** The text asked about (`effectivePath`). */
  readonly asked: string;
  /** Its directory part, for keeping the entries while the name is typed further. */
  readonly dir: string;
  readonly entries: readonly DirectoryEntry[];
  readonly truncated: boolean;
}

export interface Suggestions {
  /** The suggestions for the text as it is now. */
  readonly entries: readonly DirectoryEntry[];
  /** The server said there are more than it listed (for the text as it is now). */
  readonly truncated: boolean;
  /** The entries are the server's answer for the text as it is now, not a filtered older one. */
  readonly current: boolean;
  /** A question for the text as it is now is waiting or on its way. */
  readonly pending: boolean;
  /** The server said the text is not a path it reads (not absolute, no `~`). */
  readonly notAPath: boolean;
  /** Whether this connection can be asked at all. */
  readonly available: boolean;
  /** Asks for the text as it is now without waiting for the pause; true when it did. */
  readonly askNow: () => boolean;
}

/**
 * Suggestions for `value` while `active`. `immediate` set to true makes the next question go
 * without the pause (the field gaining the focus, a suggestion taken); it is reset here.
 */
export function useDirectorySuggestions(
  value: string,
  active: boolean,
  immediate: { current: boolean },
  machineId: MachineId | null = null,
): Suggestions {
  const info = useConnectionInfo();
  const machine = machineId ?? "";
  const asked = effectivePath(value);
  const [answer, setAnswer] = useState<Answer | null>(null);
  const [notAPath, setNotAPath] = useState<string | null>(null);
  const [pendingFor, setPendingFor] = useState<string | null>(null);
  const [, setBlocked] = useState(0);
  const seq = useRef(0);
  const applied = useRef(0);
  const now = useRef<(() => void) | null>(null);

  const server = info?.server ?? null;
  const available =
    info !== null &&
    server !== null &&
    !blocked(server, machine) &&
    (info.scopes.includes("operate") || info.scopes.includes("admin"));

  useEffect(() => {
    if (!active || !available || info === null) {
      immediate.current = false;
      setPendingFor(null);
      return;
    }
    const id = ++seq.current;
    const ask = () => {
      now.current = null;
      info
        .call("project/browse", {
          path: asked,
          limit: BROWSE_LIMIT,
          ...(machine !== "" ? { machine_id: machine as MachineId } : {}),
        })
        .then((result) => {
          if (id < applied.current) return;
          applied.current = id;
          const entries = Array.isArray(result?.entries) ? result.entries : [];
          setAnswer({
            machine,
            asked,
            dir: splitPath(asked).dir,
            entries,
            truncated: result?.truncated === true,
          });
          setNotAPath(null);
          setPendingFor((p) => (p === asked ? null : p));
        })
        .catch((error: unknown) => {
          if (id < applied.current) return;
          applied.current = id;
          setAnswer(null);
          setPendingFor((p) => (p === asked ? null : p));
          if (isRpcError(error, "invalid_params")) {
            setNotAPath(asked);
          } else if (isRpcError(error, "method_not_found") || isRpcError(error, "forbidden")) {
            // An older server, or a client that may not list directories: the field works
            // without suggestions from now on, and says nothing about it.
            block(info.server, machine);
            setBlocked((n) => n + 1);
          }
          // Anything else: no suggestions and no error here; adding the project says what
          // is wrong with the directory.
        });
    };
    setPendingFor(asked);
    const delay = immediate.current ? 0 : BROWSE_PAUSE_MS;
    immediate.current = false;
    const timer = setTimeout(ask, delay);
    now.current = () => {
      clearTimeout(timer);
      ask();
    };
    return () => {
      clearTimeout(timer);
      now.current = null;
    };
  }, [active, available, info, asked, immediate, machine]);

  const askNow = useCallback(() => {
    const run = now.current;
    if (run === null) return false;
    run();
    return true;
  }, []);

  const { dir, name } = splitPath(asked);
  const usable = available && answer !== null && answer.machine === machine && answer.dir === dir;
  const current = usable && answer.asked === asked;
  return {
    entries: usable ? fitting(answer.entries, name) : [],
    truncated: current && answer.truncated,
    current,
    pending: available && active && pendingFor === asked,
    notAPath: available && notAPath === asked,
    available,
    askNow,
  };
}
