// A starting point for a driver's capabilities: everything off.

import type { Capabilities } from "@agentcode/protocol";

/** Capabilities with every member "not supported". Spread it and turn on what you support. */
export function baseCapabilities(): Capabilities {
  return {
    commands: [],
    config: [],
    cost: "none",
    fork: false,
    images: false,
    mcp_passthrough: false,
    permission_modes: [],
    plan: false,
    questions: false,
    rate_limits: false,
    reasoning: "none",
    resume: false,
    rewind: "none",
    steer: false,
    subagents: false,
    system_prompt: "none",
    usage: "none",
  };
}
