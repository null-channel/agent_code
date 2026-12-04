// MCP servers agentcode passes to a session, in the SDK's shape.

import type { McpServer } from "@agentcode/protocol";
import type { McpServerConfig } from "@anthropic-ai/claude-agent-sdk";

/** MCP servers in the SDK's shape; transports it does not know are skipped. */
export function mcpServers(servers: readonly McpServer[]): Record<string, McpServerConfig> {
  const out: Record<string, McpServerConfig> = {};
  for (const s of servers) {
    if (s.transport === "stdio") {
      const [command, ...args] = s.command;
      if (command === undefined) continue;
      out[s.name] = { type: "stdio", command, args, env: s.env };
    } else if (s.transport === "http" || s.transport === "sse") {
      out[s.name] = { type: s.transport, url: s.url, headers: s.headers };
    }
  }
  return out;
}
