// A small hash router. The route lives after `#`, so any static file server (and the
// desktop shell) can serve the app without knowing its routes, and nothing in the route is
// ever sent to a server. Routes never carry tokens.
//
// Paths look like `/s/ses_0001` or `/settings/servers`. Patterns use `:name` segments.

import { useSyncExternalStore } from "react";

/** The path in a location hash: `#/s/x` -> `/s/x`; empty -> `/`. */
export function pathFromHash(hash: string): string {
  const raw = hash.startsWith("#") ? hash.slice(1) : hash;
  if (raw === "" || raw === "/") return "/";
  const path = raw.startsWith("/") ? raw : `/${raw}`;
  return path.length > 1 && path.endsWith("/") ? path.slice(0, -1) : path;
}

/** The href of an in-app link. */
export function hrefOf(path: string): string {
  return `#${path.startsWith("/") ? path : `/${path}`}`;
}

/**
 * Matches `path` against `pattern` (`/s/:sessionId`). Returns the decoded params, or null.
 * A trailing `/*` in the pattern matches any rest, given as param `*`.
 */
export function matchPath(pattern: string, path: string): Record<string, string> | null {
  const p = pattern.split("/").filter(Boolean);
  const s = path.split("/").filter(Boolean);
  const params: Record<string, string> = {};
  for (let i = 0; i < p.length; i++) {
    const part = p[i] as string;
    if (part === "*" && i === p.length - 1) {
      params["*"] = s.slice(i).map(safeDecode).join("/");
      return params;
    }
    const seg = s[i];
    if (seg === undefined) return null;
    if (part.startsWith(":")) params[part.slice(1)] = safeDecode(seg);
    else if (part !== seg) return null;
  }
  return s.length === p.length ? params : null;
}

function safeDecode(seg: string): string {
  try {
    return decodeURIComponent(seg);
  } catch {
    return seg;
  }
}

/** Builds a path from segments, encoding each. */
export function pathOf(...segments: string[]): string {
  return `/${segments.map(encodeURIComponent).join("/")}`;
}

function subscribe(listener: () => void): () => void {
  window.addEventListener("hashchange", listener);
  return () => window.removeEventListener("hashchange", listener);
}

function snapshot(): string {
  return pathFromHash(window.location.hash);
}

/** The current path; re-renders on navigation. */
export function usePath(): string {
  return useSyncExternalStore(subscribe, snapshot, () => "/");
}

/** Whether this history entry should open with page navigation focused. */
export function routeFocusesMain(): boolean {
  return window.history.state?.focusMain === true;
}

/** Goes to an in-app path. */
export function navigate(
  path: string,
  options: { replace?: boolean; focusMain?: boolean } = {},
): void {
  const href = hrefOf(path);
  if (options.replace === true) {
    const state = window.history.state;
    window.history.replaceState(
      options.focusMain ? { ...state, focusMain: true } : state,
      "",
      href,
    );
    window.dispatchEvent(new HashChangeEvent("hashchange"));
  } else if (window.location.hash !== href) {
    window.location.hash = href;
    // The new hash already has its own history entry. Set its focus before hashchange renders it.
    if (options.focusMain) window.history.replaceState({ focusMain: true }, "");
  }
}
