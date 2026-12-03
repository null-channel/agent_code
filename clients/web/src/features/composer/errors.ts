// Turns an error from a call into one line for the person, saying what the server said.
// Behaviour is never decided from the message text; this is for display only.

import { isClientError, isRpcError } from "@agentcode/client";

const KIND_TEXT: Readonly<Record<string, string>> = {
  timeout: "The server did not answer in time.",
  cancelled: "The call was cancelled.",
  closed: "Not connected to a server.",
  disconnected: "The connection dropped.",
  too_large: "This is larger than the server accepts in one message.",
  protocol: "The server sent an answer this version cannot read.",
};

/** A one-line description of a failed call: the server's message and its detail. */
export function describeError(error: unknown): string {
  if (isRpcError(error)) {
    let text = error.message.trim() === "" ? `Error ${error.code}` : error.message;
    const detail = error.data?.detail;
    if (typeof detail === "string" && detail !== "" && detail !== error.message) {
      text += `: ${detail}`;
    }
    if (error.codeName === "unsupported" && typeof error.data?.capability === "string") {
      text += ` (not supported: ${error.data.capability})`;
    }
    return text;
  }
  if (isClientError(error)) {
    const fixed = KIND_TEXT[error.kind];
    return fixed !== undefined && error.message === "" ? fixed : error.message || fixed || "Error";
  }
  if (error instanceof Error) return error.message;
  return String(error);
}
