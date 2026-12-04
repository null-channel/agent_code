// One control's call to the server: whether it is out, and what went wrong. A failure is
// shown next to the control that was used, and the control is usable again at once: nothing
// stays busy or disabled after a failure.

import { isRpcError } from "@agentcode/client";
import { useCallback, useEffect, useRef, useState } from "react";
import { errorMessage } from "../trust/trust";

/** What a server older than this app gets for a method it does not know. */
export const OLDER_SERVER = "This server is older than the app. Restart the server to use this.";

/** One line for a failed action: the server's message, or `OLDER_SERVER` for a method it lacks. */
export function actionErrorMessage(error: unknown): string {
  if (isRpcError(error, "method_not_found")) return OLDER_SERVER;
  return errorMessage(error);
}

export interface Action {
  /** True while the call is out. */
  readonly busy: boolean;
  /** The last failure's message, until the next attempt or `clear`. */
  readonly error: string | null;
  /** Runs `f`, recording its failure. Resolves true when it succeeded. */
  readonly run: (f: () => Promise<unknown>) => Promise<boolean>;
  readonly clear: () => void;
}

export function useAction(): Action {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);
  const run = useCallback(async (f: () => Promise<unknown>): Promise<boolean> => {
    setBusy(true);
    setError(null);
    try {
      await f();
      return true;
    } catch (e) {
      if (live.current) setError(actionErrorMessage(e));
      return false;
    } finally {
      if (live.current) setBusy(false);
    }
  }, []);
  const clear = useCallback(() => setError(null), []);
  return { busy, error, run, clear };
}
