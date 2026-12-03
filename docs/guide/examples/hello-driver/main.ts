// A minimal agentcode driver: every turn answers "Hello" and repeats the prompt.
import type { ContentBlock } from "@agentcode/protocol";
import {
  baseCapabilities,
  type Driver,
  lowerInput,
  notFound,
  runStdioDriver,
  unsupported,
} from "@agentcode/driver-sdk";

let turns = 0;

const driver: Driver = {
  descriptor: { kind: "hello", name: "Hello", version: "0.1.0" },

  // Called for `agentcode agents --probe` and when the server starts.
  probe: async () => ({ installed: true, authenticated: true, models: [], config: [] }),

  // Called for each new session. `events` sends what happens in the session.
  open: async (params, events) => ({
    result: { capabilities: baseCapabilities(), config: params.config ?? {} },
    session: {
      async startTurn(input: ContentBlock[]) {
        const turnId = `t${++turns}`;
        const itemId = `${turnId}-reply`;
        events.startTurn(turnId);
        events.itemStarted({ id: itemId, status: "in_progress", kind: "agent_message", text: "" });
        events.itemDelta(itemId, "text", "Hello. You said: ");
        events.itemDelta(itemId, "text", lowerInput(input).text);
        events.completeOpenItem(itemId);
        events.completeTurn("end_turn");
      },
      async interrupt() {},
      async resolveRequest(requestId: string) {
        throw notFound(`no open request ${requestId}`);
      },
      async setConfig() {
        throw unsupported("config");
      },
      async close() {},
    },
  }),
};

void runStdioDriver(driver);
