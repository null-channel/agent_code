// The session's title. Claude Code names its sessions itself; the bridge passes that name on as
// one `session_title` event, with no usage (it is not a request of the bridge's), and makes no
// model request of its own for it.
//
// The SDK (0.3.334) has no message in the query stream that announces the title, so the bridge
// reads it with `getSessionInfo` once the first turn's result came. In that answer
// `customTitle` is the person's custom title or else Claude Code's generated title (the SDK
// builds it as `customTitle || aiTitle`), so for a session the bridge watches (new, opened
// without a title) it is the title: Claude Code's own, or a rename the person made inside
// Claude Code. Either is passed on, trimmed, when it is not blank. `summary` plays no part:
// before a title exists it is the LAST prompt (`customTitle || lastPrompt || summaryHint ||
// firstPrompt`), not a title. Not there yet: it looks again a few times with growing pauses,
// then once more when the second turn ends, and then never again. It reads nothing but what
// the SDK function returns: no files of Claude Code's, no credentials, no session tokens
// (architecture.md section 11, O1).
//
// A session opened with a title (`OpenParams.title`) gets it as the SDK's `Options.title` and
// is not watched; neither is a resumed session.

import type { Logger } from "@agentcode/driver-sdk";
import type { SDKSessionInfo } from "@anthropic-ai/claude-agent-sdk";
import type { ClaudeSdk } from "./sdk.js";
import { messageOf } from "./util.js";

/**
 * Pauses between looks after the first turn's result: one look at once, then one after each
 * pause (6.5 s in all). One more look follows the second turn's result at the latest.
 */
export const TITLE_DELAYS_MS: readonly number[] = [500, 1000, 2000, 3000];

/** The title a session was opened with, when it has one that is not blank. */
export function openTitle(title: string | undefined): string | undefined {
  return title !== undefined && title.trim() !== "" ? title : undefined;
}

/**
 * The title of a watched session in `info`: `customTitle` (Claude Code's generated title, or a
 * rename made inside Claude Code), trimmed, when it is not blank; `undefined` when not yet.
 */
export function harnessTitle(info: SDKSessionInfo | undefined): string | undefined {
  const title = info?.customTitle;
  if (typeof title !== "string") return undefined;
  const trimmed = title.trim();
  return trimmed === "" ? undefined : trimmed;
}

/** What a watch needs. */
export interface TitleWatchDeps {
  sdk: Pick<ClaudeSdk, "getSessionInfo">;
  /** Claude's session id. */
  sessionId: string;
  /** The session's directory (where Claude keeps its transcript). */
  dir: string;
  /** Sends the title (`SessionEmitter.sessionTitle`). */
  send: (title: string) => void;
  log: Logger;
  /** Pauses between looks after the first turn. Default `TITLE_DELAYS_MS`. */
  delaysMs?: readonly number[];
}

/** Watches a new session for Claude Code's title and passes it on once. */
export class TitleWatch {
  private turns = 0;
  private stopped = false;
  /** Looks are running (the first turn's, or the last one). */
  private running = false;
  /** The second turn ended while the first turn's looks were running: look now, then stop. */
  private lastCall = false;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private wake: (() => void) | undefined;

  constructor(private readonly deps: TitleWatchDeps) {}

  /** A turn ended (its result came, or it was interrupted). */
  turnEnded(): void {
    if (this.stopped) return;
    this.turns++;
    if (this.turns === 1) {
      void this.run([0, ...(this.deps.delaysMs ?? TITLE_DELAYS_MS)]);
    } else if (this.turns === 2) {
      if (this.running) {
        this.lastCall = true;
        this.cutPause();
      } else {
        void this.run([0]);
      }
    }
  }

  /** The session closed or died: no more looks, nothing sent, no timer left. */
  stop(): void {
    this.stopped = true;
    this.cutPause();
  }

  /** True once the watch is over. */
  get done(): boolean {
    return this.stopped;
  }

  private async run(pauses: readonly number[]): Promise<void> {
    this.running = true;
    try {
      let next = 0;
      while (!this.stopped) {
        if (!this.lastCall) {
          const pause = pauses[next++];
          if (pause === undefined) break;
          // The second turn's end cuts a pause short: the look after it is the last.
          if (pause > 0) await this.pause(pause);
          if (this.stopped) return;
        }
        // A second turn ending while this look runs gets a look of its own after it.
        const last = this.lastCall;
        if ((await this.look()) || last) {
          this.stopped = true;
          return;
        }
      }
      // Every look after the first turn found nothing: the second turn's end looks once more.
      if (this.turns >= 2) this.stopped = true;
    } finally {
      this.running = false;
    }
  }

  /** Looks once. True when the watch is over (the title was sent, or the session closed). */
  private async look(): Promise<boolean> {
    const { sdk, sessionId, dir, log } = this.deps;
    let info: SDKSessionInfo | undefined;
    try {
      info = await sdk.getSessionInfo(sessionId, { dir });
    } catch (err) {
      log(`reading the session's title failed: ${messageOf(err)}`);
      return false;
    }
    if (this.stopped) return true;
    const title = harnessTitle(info);
    if (title === undefined) return false;
    try {
      this.deps.send(title);
    } catch (err) {
      log(`passing the session's title on failed: ${messageOf(err)}`);
    }
    return true;
  }

  private pause(ms: number): Promise<void> {
    return new Promise((resolve) => {
      this.wake = resolve;
      this.timer = setTimeout(resolve, ms);
      this.timer.unref?.();
    });
  }

  private cutPause(): void {
    if (this.timer !== undefined) clearTimeout(this.timer);
    this.timer = undefined;
    const wake = this.wake;
    this.wake = undefined;
    wake?.();
  }
}
