// A tiny example driver: it answers every turn by streaming the user's text back, word by word.
// Run it as a process with `runStdioDriver(createEchoDriver())` (see ./main.ts).

import type { ContentBlock, DriverOpenParams } from "@agentcode/protocol";
import { baseCapabilities } from "../capabilities.js";
import type { SessionEmitter } from "../emitter.js";
import { invalidState, notFound, unsupported } from "../errors.js";
import { lowerInput } from "../lower.js";
import type { Driver, DriverSessionHandler, OpenedSession } from "../types.js";

/** Creates the echo driver. `delayMs` is the pause between words. */
export function createEchoDriver(delayMs = 0): Driver {
  return {
    descriptor: { kind: "echo", name: "Echo", version: "0.1.0" },
    probe: async () => ({ installed: true, authenticated: true, models: [], config: [] }),
    open: async (params: DriverOpenParams, events: SessionEmitter): Promise<OpenedSession> => {
      const capabilities = { ...baseCapabilities(), resume: true };
      const resumeToken = params.resume ?? `echo:${params.session_id}`;
      return {
        result: { capabilities, config: params.config ?? {}, resume_token: resumeToken },
        session: new EchoSession(events, delayMs),
      };
    },
  };
}

class EchoSession implements DriverSessionHandler {
  private turns = 0;
  private stop: (() => void) | undefined;

  constructor(
    private readonly events: SessionEmitter,
    private readonly delayMs: number,
  ) {}

  async startTurn(input: ContentBlock[]): Promise<void> {
    if (this.events.turnId !== undefined) throw invalidState("a turn is running");
    const turnId = `t${++this.turns}`;
    this.events.startTurn(turnId);
    void this.reply(turnId, lowerInput(input).text);
  }

  private async reply(turnId: string, text: string): Promise<void> {
    let stopped = false;
    this.stop = () => {
      stopped = true;
    };
    const itemId = `${turnId}-reply`;
    this.events.itemStarted({ id: itemId, status: "in_progress", kind: "agent_message", text: "" });
    const words = text.split(/(\s+)/).filter((w) => w !== "");
    for (const word of words) {
      await new Promise((r) => setTimeout(r, this.delayMs));
      if (stopped) return;
      this.events.itemDelta(itemId, "text", word);
    }
    this.events.completeOpenItem(itemId);
    this.events.completeTurn("end_turn", { usage: { tool_calls: 0 } });
    this.stop = undefined;
  }

  async interrupt(): Promise<void> {
    if (this.stop === undefined) return;
    this.stop();
    this.stop = undefined;
    this.events.completeTurn("interrupted");
  }

  async resolveRequest(requestId: string): Promise<void> {
    throw notFound(`no request ${requestId}`);
  }

  async setConfig(): Promise<never> {
    throw unsupported("config");
  }

  async close(): Promise<void> {
    await this.interrupt();
  }
}
