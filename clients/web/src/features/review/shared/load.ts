// Loading one server answer into component state, with a reload and no stale results: an
// answer that arrives after the key changed (or the component unmounted) is dropped.

import { isRpcError } from "@agentcode/client";
import { useCallback, useEffect, useRef, useState } from "react";
import type { ConnectionInfo } from "../../../extensions/types";

/** The state of one load. */
export type Loaded<T> =
  | { readonly state: "idle" }
  | { readonly state: "loading" }
  | { readonly state: "ok"; readonly value: T }
  | { readonly state: "error"; readonly error: unknown };

/**
 * Runs `load` whenever `key` changes (and on `reload()`); `key` null means nothing to load.
 * `key` must capture everything `load` depends on.
 */
export function useLoad<T>(
  key: string | null,
  load: () => Promise<T>,
): [Loaded<T>, () => void, (value: T) => void] {
  const [state, setState] = useState<Loaded<T>>(
    key === null ? { state: "idle" } : { state: "loading" },
  );
  const [nonce, setNonce] = useState(0);
  const loadRef = useRef(load);
  loadRef.current = load;
  const shownKey = useRef<string | null>(key);

  useEffect(() => {
    void nonce;
    const sameKey = shownKey.current === key;
    shownKey.current = key;
    if (key === null) {
      setState({ state: "idle" });
      return;
    }
    let live = true;
    // A reload of the same thing keeps what is shown until the answer arrives.
    setState((s) => (sameKey && s.state === "ok" ? s : { state: "loading" }));
    loadRef.current().then(
      (value) => {
        if (live) setState({ state: "ok", value });
      },
      (error: unknown) => {
        if (live) setState({ state: "error", error });
      },
    );
    return () => {
      live = false;
    };
  }, [key, nonce]);

  const reload = useCallback(() => setNonce((n) => n + 1), []);
  const set = useCallback((value: T) => setState({ state: "ok", value }), []);
  return [state, reload, set];
}

const handshakes = new WeakMap<object, number>();
let nextHandshake = 0;

/**
 * A key for one connection: the server's id and the handshake. It changes when the person
 * switches to another server and when the connection is made again, so what a page loaded
 * from one server is never shown (or acted on) under another, and a load that failed while
 * disconnected runs again once connected. Null while not connected.
 */
export function connectionKey(connection: ConnectionInfo | null): string | null {
  if (connection === null) return null;
  let n = handshakes.get(connection.server);
  if (n === undefined) {
    nextHandshake += 1;
    n = nextHandshake;
    handshakes.set(connection.server, n);
  }
  return `${connection.server.server.id}#${n}`;
}

/** A sentence for an error from a call. Never the raw stack. */
export function errorText(error: unknown): string {
  if (isRpcError(error)) {
    if (error.codeName === "forbidden") {
      const scope = error.data?.required_scope;
      return scope !== undefined
        ? `This token lacks the "${scope}" scope this needs.`
        : "This token is not allowed to do this.";
    }
    const detail = error.data?.detail;
    return detail !== undefined && detail !== "" ? `${error.message}: ${detail}` : error.message;
  }
  if (error instanceof Error) return error.message;
  return String(error);
}

/** True for the error `workspace/*` returns on a project without checkpoints. */
export function isNoCheckpoints(error: unknown): boolean {
  return isRpcError(error, "unsupported") && error.data?.capability === "workspace.checkpoints";
}
