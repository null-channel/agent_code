// The resume token: an opaque string to the server, JSON naming the Claude session to resume.
// It names a conversation transcript, never a credential.

import { invalidParams } from "@agentcode/driver-sdk";

const VERSION = 1;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/** The token for a Claude session id. */
export function encodeToken(claudeSessionId: string): string {
  return JSON.stringify({ v: VERSION, claude_session: claudeSessionId });
}

/** The Claude session id in a token. Throws `invalid_params` for a token this bridge never issued. */
export function decodeToken(token: string): string {
  let parsed: unknown;
  try {
    parsed = JSON.parse(token);
  } catch {
    throw invalidParams("not a resume token issued by the Claude agent");
  }
  const t = parsed as { v?: unknown; claude_session?: unknown };
  if (t.v !== VERSION || typeof t.claude_session !== "string" || !UUID.test(t.claude_session)) {
    throw invalidParams("not a resume token issued by the Claude agent");
  }
  return t.claude_session;
}
