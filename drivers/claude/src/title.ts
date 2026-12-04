// The session's title. Claude Code names its sessions itself; the bridge passes that name on as
// one `session_title` event, with no usage (it is not a request of the bridge's), and makes no
// model request of its own for it.
//
// The SDK (0.3.334) has no message in the query stream that announces the title, so the bridge
// reads it with `getSessionInfo` once the first turn's result came: Claude Code's own title is
// the `summary` when that is not empty, there is no `customTitle`, and `summary` is not just
// the first prompt (which is what `summary` falls back to before a title exists). Not there
// yet: it looks again a few times with growing pauses, then once more when the second turn
// ends, and then never again. It reads nothing but what the SDK function returns: no files of
// Claude Code's, no credentials, no session tokens (architecture.md section 11, O1).
//
// A session opened with a title (`OpenParams.title`) gets it as the SDK's `Options.title` and
// is not watched; neither is a resumed session.

import type { Logger } from "@agentcode/driver-sdk";
import type { SDKSessionInfo, SDKUserMessage } from "@anthropic-ai/claude-agent-sdk";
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

/** The text of a user message the bridge sent. */
export function promptText(message: SDKUserMessage): string {
  const content = message.message.content;
  if (typeof content === "string") return content;
  const parts: string[] = [];
  for (const block of content) {
    if (block.type === "text") parts.push(block.text);
  }
  return parts.join("\n");
}

const collapse = (s: string): string => s.replace(/\s+/g, " ").trim();
const ELLIPSES = ["…", "..."];

/** True when `summary` is `prompt`, its first line, or a cut of it marked with an ellipsis. */
function echoes(summary: string, prompt: string | undefined): boolean {
  if (prompt === undefined) return false;
  const p = collapse(prompt);
  if (p === "") return false;
  const firstLine = collapse(prompt.trim().split("\n")[0] ?? "");
  if (summary === p || summary === firstLine) return true;
  for (const e of ELLIPSES) {
    if (summary.endsWith(e)) {
      const stem = collapse(summary.slice(0, -e.length));
      if (stem !== "" && p.startsWith(stem)) return true;
    }
  }
  return false;
}

/**
 * Claude Code's own title in `info`: a string when there is one; `null` when there never will
 * be one to pass on (someone named the session: `customTitle`); `undefined` when not yet.
 * `sent` is the first prompt's text as the bridge sent it.
 */
export function harnessTitle(
  info: SDKSessionInfo | undefined,
  sent: string | undefined,
): string | null | undefined {
  if (info === undefined) return undefined;
  if (typeof info.customTitle === "string" && info.customTitle.trim() !== "") return null;
  const summary = typeof info.summary === "string" ? collapse(info.summary) : "";
  if (summary === "") return undefined;
  if (echoes(summary, info.firstPrompt) || echoes(summary, sent)) return undefined;
  return info.summary.trim();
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
  private prompt: string | undefined;
  private turns = 0;
  private stopped = false;
  /** Looks are running (the first turn's, or the last one). */
  private running = false;
  /** The second turn ended while the first turn's looks were running: look now, then stop. */
  private lastCall = false;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private wake: (() => void) | undefined;

  constructor(private readonly deps: TitleWatchDeps) {}

  /** A turn's prompt was sent. Only the first one counts. */
  promptSent(text: string): void {
    this.prompt ??= text;
  }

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

  /** Looks once. True when the watch is over (sent, or nothing will ever be sent). */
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
    const title = harnessTitle(info, this.prompt);
    if (title === undefined) return false;
    if (title !== null) {
      try {
        this.deps.send(title);
      } catch (err) {
        log(`passing the session's title on failed: ${messageOf(err)}`);
      }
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
