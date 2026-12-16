import type { Request } from "@agentcode/protocol";

/** A live question that can be answered while the turn keeps running. */
export function isAsyncQuestion(request: Request): boolean {
  return request.kind === "question" && request.liveness === "live_async";
}
