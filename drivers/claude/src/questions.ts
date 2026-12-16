// Questions never gets the coding preset, tool broker or any settings sources.
// The pinned SDK's verbatimPrompts prevents implicit @file and slash expansion.
import type { Capabilities } from "@agentcode/protocol";
import type { Options } from "@anthropic-ai/claude-agent-sdk";

export function supportsVerbatimPrompts(version: string | undefined): boolean {
  const match = version?.match(/^(\d+)\.(\d+)\.(\d+)$/);
  if (!match) return false;
  const major = Number(match[1]);
  const minor = Number(match[2]);
  const patch = Number(match[3]);
  return major > 2 || (major === 2 && (minor > 1 || (minor === 1 && patch >= 248)));
}

export function questionCapabilities(caps: Capabilities): Capabilities {
  return {
    ...caps,
    commands: [],
    config: caps.config.filter((o) => o.key === "model" || o.key === "effort"),
    permission_modes: [],
    fork: false,
    images: false,
    mcp_passthrough: false,
    plan: false,
    questions: false,
    rewind: "none",
    subagents: false,
  };
}

export function questionOptions(): Options {
  return {
    tools: [],
    skills: [],
    settingSources: [],
    settings: { disableAllHooks: true, autoMemoryEnabled: false },
    mcpServers: {},
    strictMcpConfig: true,
    verbatimPrompts: true,
    enableFileCheckpointing: false,
    allowDangerouslySkipPermissions: false,
    permissionMode: "dontAsk",
    canUseTool: async () => ({ behavior: "deny", message: "Questions has no tools." }),
    systemPrompt:
      "Answer questions using only this conversation. You have no tools or access to files or commands.",
  };
}
