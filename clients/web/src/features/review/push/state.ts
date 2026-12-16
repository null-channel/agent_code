// What a session's Push control shows besides the status: whether the dialog that shows
// what will be pushed is open, whether a push or a pull request is under way, the last
// failure or pull request to show, and the auto-push choice just made. One store per
// session, shared by the Changes tab, the changes beside the conversation and the `:push`
// and `:pr` commands, so a push started in one is seen in all.
//
// The actions here call the server and record the outcome; they never throw.

import { isUnavailable, ValueStore } from "@agentcode/client";
import type { SessionId, WorkspacePushResult } from "@agentcode/protocol";
import { rememberAutoPush } from "../../../common/auto-push";
import type { Call } from "../../../extensions/types";
import { errorText } from "../shared/load";

/** One line under the button: a failure, or the pull request just opened. */
export type PushNotice =
  | { readonly kind: "error"; readonly text: string }
  | { readonly kind: "pull_request"; readonly url: string };

/** What the dialog is for: a push, or a push and then a pull request. */
export type PushDialogMode = "push" | "pull_request";

/** What a person wrote for a pull request; an empty title or description is left out. */
export interface PullRequestText {
  readonly title?: string;
  readonly body?: string;
  readonly draft?: boolean;
}

export interface PushState {
  /** The dialog that is open, where what will be pushed is looked over first. */
  readonly dialog: PushDialogMode | null;
  /** What is under way. */
  readonly busy: "push" | "pull_request" | "auto_push" | null;
  /** The line to show from an action taken here, until the next push or until dismissed. */
  readonly notice: PushNotice | null;
  /** The `at` of the last `workspace.pushed` acted on. */
  readonly seenPushAt: string | null;
  /** The `at` of a failed automatic push that is no longer shown. */
  readonly dismissedPushAt: string | null;
  /** The auto-push value the server accepted, until the session's config shows it. */
  readonly autoPush: boolean | null;
  /** Bumped when the working directory changed here (a push, a revert): read the status again. */
  readonly seq: number;
}

const INITIAL: PushState = {
  dialog: null,
  busy: null,
  notice: null,
  seenPushAt: null,
  dismissedPushAt: null,
  autoPush: null,
  seq: 0,
};

const stores = new Map<SessionId, ValueStore<PushState>>();

/** The store of one session. */
export function pushStore(session: SessionId): ValueStore<PushState> {
  let store = stores.get(session);
  if (store === undefined) {
    store = new ValueStore<PushState>(INITIAL);
    stores.set(session, store);
  }
  return store;
}

/** Forgets every session's state; for tests. */
export function resetPushState(): void {
  stores.clear();
}

function update(session: SessionId, change: (s: PushState) => Partial<PushState>): void {
  const store = pushStore(session);
  const s = store.getSnapshot();
  store.set({ ...s, ...change(s) });
}

/** The working directory changed: the status is read again. */
export function touchWorkspace(session: SessionId): void {
  update(session, (s) => ({ seq: s.seq + 1 }));
}

/** Opens the dialog that shows what will be pushed and takes the message. */
export function openPushDialog(session: SessionId, mode: PushDialogMode): void {
  update(session, () => ({ dialog: mode }));
}

/** Closes it; a push under way goes on. */
export function closePushDialog(session: SessionId): void {
  if (pushStore(session).getSnapshot().dialog !== null) update(session, () => ({ dialog: null }));
}

/** Hides the line under the button, and a failed automatic push shown there. */
export function dismissNotice(session: SessionId, lastPushAt: string | null): void {
  update(session, () => ({ notice: null, dismissedPushAt: lastPushAt }));
}

/**
 * A `workspace.pushed` arrived. A failure from a call made here keeps its line (the call's
 * error carries more than the event); anything else replaces it.
 */
export function sawPush(
  session: SessionId,
  push: { readonly at: string; readonly error?: string; readonly automatic?: boolean },
): void {
  update(session, (s) => {
    if (s.seenPushAt === push.at) return {};
    const keep = push.error !== undefined && push.automatic !== true;
    return { seenPushAt: push.at, ...(keep ? {} : { notice: null }) };
  });
}

/** The session's config changed: the value accepted here is no longer needed. */
export function sawConfig(session: SessionId): void {
  if (pushStore(session).getSnapshot().autoPush !== null)
    update(session, () => ({ autoPush: null }));
}

function errorLine(prefix: string, error: unknown): PushNotice {
  const text = isUnavailable(error)
    ? "The computer this session is on is not connected."
    : errorText(error);
  return { kind: "error", text: `${prefix}: ${text}` };
}

function start(session: SessionId, busy: PushState["busy"], lastPushAt: string | null): boolean {
  if (pushStore(session).getSnapshot().busy !== null) return false;
  update(session, () => ({ busy, notice: null, dismissedPushAt: lastPushAt }));
  return true;
}

/**
 * `workspace/push`, with `message` for the commit it makes (empty: the server's own, the
 * session's title). The result, or null when it failed or another action was under way.
 */
export async function push(
  call: Call,
  session: SessionId,
  lastPushAt: string | null,
  message = "",
  finish?: (message: string) => Promise<WorkspacePushResult>,
): Promise<WorkspacePushResult | null> {
  if (!start(session, "push", lastPushAt)) return null;
  try {
    const text = message.trim();
    const result = finish
      ? await finish(text)
      : await call("workspace/push", {
          session_id: session,
          ...(text !== "" ? { message: text } : {}),
        });
    update(session, (s) => ({ busy: null, seq: s.seq + 1 }));
    return result;
  } catch (error) {
    update(session, (s) => ({
      busy: null,
      seq: s.seq + 1,
      notice: errorLine(finish ? "Workflow failed" : "Push failed", error),
    }));
    return null;
  }
}

/**
 * `workspace/pull_request`, then opens its address outside the app. The address, or null
 * when it failed or another action was under way.
 */
export async function pullRequest(
  call: Call,
  session: SessionId,
  lastPushAt: string | null,
  open: (url: string) => void,
  text: PullRequestText = {},
): Promise<string | null> {
  if (!start(session, "pull_request", lastPushAt)) return null;
  try {
    const title = text.title?.trim() ?? "";
    const body = text.body?.trim() ?? "";
    const result = await call("workspace/pull_request", {
      session_id: session,
      ...(title !== "" ? { title } : {}),
      ...(body !== "" ? { body } : {}),
      ...(text.draft === true ? { draft: true } : {}),
    });
    update(session, (s) => ({
      busy: null,
      seq: s.seq + 1,
      notice: { kind: "pull_request", url: result.url },
    }));
    open(result.url);
    return result.url;
  } catch (error) {
    update(session, (s) => ({
      busy: null,
      seq: s.seq + 1,
      notice: errorLine("Pull request failed", error),
    }));
    return null;
  }
}

/** Turns "Push after every turn" on or off, and remembers the choice for new sessions. */
export async function setAutoPush(call: Call, session: SessionId, on: boolean): Promise<void> {
  const store = pushStore(session);
  if (store.getSnapshot().busy !== null) return;
  update(session, () => ({ busy: "auto_push" }));
  try {
    const result = await call("session/set_config", {
      session_id: session,
      key: "auto_push",
      value: on,
    });
    rememberAutoPush(localStorageOrNull(), on);
    update(session, () => ({ busy: null, autoPush: result.config.auto_push ?? on }));
  } catch (error) {
    update(session, () => ({ busy: null, notice: errorLine("Not changed", error) }));
  }
}

function localStorageOrNull(): Storage | null {
  try {
    return typeof window === "undefined" ? null : window.localStorage;
  } catch {
    return null;
  }
}
