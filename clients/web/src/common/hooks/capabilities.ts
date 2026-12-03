// Capability checks. Nothing in the app checks an agent's or a driver's name: controls
// appear or hide from the session's capabilities (docs/clients.md section 3).

import type { Capabilities, PermissionMode, Scope } from "@agentcode/protocol";

/** Capabilities that are on or off. */
export type BooleanCapability = {
  [K in keyof Capabilities]: Capabilities[K] extends boolean ? K : never;
}[keyof Capabilities];

/** Capabilities that are a level, where `none` means off. */
export type LevelCapability = "reasoning" | "rewind" | "usage" | "cost" | "system_prompt";

/**
 * True when `caps` has the capability: a boolean one is true, a level one is anything but
 * `none` (an unknown level counts as on), a list one is not empty. False when `caps` is
 * null or undefined (not known yet).
 */
export function hasCapability(
  caps: Capabilities | null | undefined,
  name: BooleanCapability | LevelCapability | "commands" | "config" | "permission_modes",
): boolean {
  if (caps === null || caps === undefined) return false;
  const value: unknown = caps[name];
  if (typeof value === "boolean") return value;
  if (typeof value === "string") return value !== "none";
  if (Array.isArray(value)) return value.length > 0;
  return false;
}

/**
 * The hook form of `hasCapability`, for components that receive capabilities as props:
 * `const canSteer = useCapability(capabilities, "steer")`.
 */
export function useCapability(
  caps: Capabilities | null | undefined,
  name: Parameters<typeof hasCapability>[1],
): boolean {
  return hasCapability(caps, name);
}

/** True when the session's driver enforces this permission mode natively. */
export function supportsPermissionMode(
  caps: Capabilities | null | undefined,
  mode: PermissionMode,
): boolean {
  return caps?.permission_modes.includes(mode) ?? false;
}

/** True when the connection holds a scope (`read`, `operate`, `admin`). */
export function hasScope(scopes: readonly Scope[] | null | undefined, scope: Scope): boolean {
  return scopes?.includes(scope) ?? false;
}
