// Whether a session's work can be pushed from here, and where it stands: the capability of
// the computer the session is on, and `workspace/status`, read when the changes are first
// shown, when a turn starts or ends, after a push (here or automatic) and after a revert.
// Nothing polls.

import { machineById, sessionMachine } from "@agentcode/client";
import type { WorkspaceStatusResult } from "@agentcode/protocol";
import { useCallback, useEffect, useRef } from "react";
import { hasScope, safeUrl, useHost, useStore } from "../../../common";
import { useConnectionInfo, useServerView } from "../../../common/hooks/app";
import type { SessionFeatureProps } from "../../../extensions/types";
import { changesKey } from "../changes/turns";
import { connectionKey, useLoad } from "../shared/load";
import { type PushState, pushStore, sawConfig, sawPush } from "./state";

/**
 * True when the computer the session is on has `workspace/status` and `workspace/push`
 * and this connection may act. This computer's capabilities are the handshake's; another
 * computer's are those the server relays for it.
 */
export function usePushCapable(props: SessionFeatureProps): boolean {
  const server = useServerView();
  if (!hasScope(props.scopes, "operate")) return false;
  const machine = sessionMachine(server, props.session);
  if (machine === null || machine === undefined) {
    return props.serverCapabilities.workspace.push === true;
  }
  return machineById(server, machine)?.capabilities?.workspace.push === true;
}

/** Opens an address outside the app: the desktop shell's browser, or a new tab. */
export function useOpenOutside(): (url: string) => void {
  const { openLink } = useHost();
  return useCallback(
    (address: string) => {
      const url = safeUrl(address);
      if (url === null) return;
      if (openLink !== undefined) openLink({ url, text: url });
      else window.open(url, "_blank", "noopener,noreferrer");
    },
    [openLink],
  );
}

export interface PushView {
  /** The status, or null when there is nothing to push to (or it is not known yet). */
  readonly status: WorkspaceStatusResult | null;
  readonly state: PushState;
  /** "Push after every turn", as last accepted. */
  readonly autoPush: boolean;
}

/** The status and state of a session's Push control; null status when it is not offered. */
export function usePush(props: SessionFeatureProps, capable: boolean): PushView {
  const { view, session, call } = props;
  const connection = connectionKey(useConnectionInfo());
  const state = useStore(pushStore(session.id));
  const lastPush = view.lastPush;

  const key =
    capable && connection !== null && view.unreachable === null
      ? `${connection}|${session.id}`
      : null;
  const [status, reload] = useLoad(key, () => call("workspace/status", { session_id: session.id }));

  // Read again when the files may have changed, without dropping what is shown meanwhile.
  const trigger = `${changesKey(view)}|${lastPush?.at ?? ""}|${state.seq}`;
  const shown = useRef(trigger);
  useEffect(() => {
    if (shown.current === trigger) return;
    shown.current = trigger;
    if (key !== null) reload();
  }, [trigger, key, reload]);

  useEffect(() => {
    if (lastPush !== null) sawPush(session.id, lastPush);
  }, [lastPush, session.id]);

  const configured = view.config?.auto_push === true;
  useEffect(() => {
    void configured;
    sawConfig(session.id);
  }, [configured, session.id]);

  const value = status.state === "ok" ? status.value : null;
  const usable = value?.git === true && value.remote !== undefined ? value : null;
  return { status: usable, state, autoPush: state.autoPush ?? configured };
}

/** What the button will do, from the status: its label, and whether there is anything to do. */
export function pushLabel(
  status: WorkspaceStatusResult,
  toMain: boolean,
): { label: string; todo: boolean } {
  if (status.changed > 0) {
    const files = status.changed === 1 ? "1 file" : `${status.changed} files`;
    return { label: `Commit ${files} and push`, todo: true };
  }
  // A worktree's own branch can remain unpublished after landing on main.
  const unpushed =
    toMain && status.unpushed !== undefined
      ? status.unpushed > 0
      : !status.published || (status.ahead ?? 0) > 0;
  return unpushed ? { label: "Push", todo: true } : { label: "Pushed", todo: false };
}
