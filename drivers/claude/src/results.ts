// Small mappings from SDK messages to protocol values: stop reasons, rate limits, account state.

import type { Billing, RateLimitInfo, StopReason } from "@agentcode/protocol";
import type {
  AccountInfo,
  SDKRateLimitInfo,
  SDKResultMessage,
} from "@anthropic-ai/claude-agent-sdk";

/** Why a turn ended, from its last result. */
export function stopReasonOf(
  r: SDKResultMessage,
  interrupted: boolean,
): { stop: StopReason; error?: string } {
  if (interrupted) return { stop: "interrupted" };
  if (r.subtype === "success") {
    if (r.stop_reason === "refusal") return { stop: "refusal" };
    if (r.is_error) return { stop: "error", error: r.result || "Claude reported an error" };
    return { stop: "end_turn" };
  }
  if (r.subtype === "error_max_turns") return { stop: "max_turns" };
  const detail = r.errors.join("; ");
  if (r.subtype === "error_during_execution") {
    return { stop: "error", error: detail || "Claude stopped with an error" };
  }
  return { stop: "other", error: detail || r.subtype };
}

/** Claude's rate-limit state in protocol terms. */
export function rateLimitInfo(info: SDKRateLimitInfo): RateLimitInfo {
  const out: RateLimitInfo = {
    status:
      info.status === "allowed_warning"
        ? "warning"
        : info.status === "rejected"
          ? "rejected"
          : "allowed",
  };
  if (info.rateLimitType !== undefined) out.limit = info.rateLimitType;
  if (info.resetsAt !== undefined && Number.isFinite(info.resetsAt)) {
    // Seconds since the epoch; a value this large can only be milliseconds.
    const ms = info.resetsAt > 1e12 ? info.resetsAt : info.resetsAt * 1000;
    out.resets_at = new Date(ms).toISOString();
  }
  if (info.utilization !== undefined && Number.isFinite(info.utilization)) {
    const u = info.utilization > 1 ? info.utilization / 100 : info.utilization;
    out.used_fraction = Math.min(1, Math.max(0, u));
  }
  return out;
}

/**
 * Whether Claude is signed in and how it pays, from the account Claude reports at startup. Only
 * these two facts are kept; nothing else from the account (no email, no token source) leaves this
 * function.
 */
export function accountState(account: AccountInfo | undefined): {
  authenticated: boolean | undefined;
  billing: Billing | undefined;
} {
  if (account === undefined) return { authenticated: undefined, billing: undefined };
  if (account.apiProvider !== undefined && account.apiProvider !== "firstParty") {
    // Bedrock, Vertex, Foundry and gateways authenticate outside Claude; it cannot tell.
    return { authenticated: undefined, billing: "metered" };
  }
  const apiKey = account.apiKeySource !== undefined && account.apiKeySource !== "none";
  const subscription = account.subscriptionType !== undefined && account.subscriptionType !== "";
  const token = account.tokenSource !== undefined && account.tokenSource !== "none";
  const signedIn = apiKey || subscription || token || (account.email ?? "") !== "";
  const billing: Billing | undefined = subscription
    ? "subscription"
    : apiKey
      ? "metered"
      : undefined;
  return { authenticated: signedIn, billing };
}
