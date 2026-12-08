// Collects the features under `src/features/*/index.ts(x)` at build time. Nothing has to be
// listed by hand: a new directory with an `index.ts` exporting `feature` is picked up.
//
// Rules the registry enforces, with a console warning when broken:
// - `feature.id` must equal the directory name (the module is skipped otherwise).
// - Each session slot is filled once. When two features fill the same slot, the slot's
//   owner (see SLOT_OWNERS) wins; otherwise the first by directory name.
// - Tab, settings page and sidebar action ids are unique; later duplicates are dropped.
// - Feature routes must not use a built-in prefix.

import type { ComponentType } from "react";
import type {
  Feature,
  GlobalProps,
  RouteContribution,
  SessionFeatureProps,
  SessionHeaderAction,
  SessionSlots,
  SessionTab,
  SettingsPage,
  SidebarAction,
} from "./types";

/** Which directory owns which slot. */
export const SLOT_OWNERS: Readonly<Record<keyof SessionSlots, string>> = {
  changes: "review",
  timeline: "timeline",
  requests: "composer",
  composer: "composer",
};

/** Paths the frame owns. */
export const RESERVED_PREFIXES = ["/s/", "/p/", "/settings"] as const;

/** Every contribution, merged and ordered. */
export interface Registry {
  readonly features: readonly Feature[];
  readonly slots: {
    readonly [K in keyof SessionSlots]?: ComponentType<SessionFeatureProps>;
  };
  readonly tabs: readonly SessionTab[];
  readonly headerActions: readonly SessionHeaderAction[];
  readonly routes: readonly RouteContribution[];
  readonly settings: readonly SettingsPage[];
  readonly sidebar: readonly SidebarAction[];
  readonly global: readonly ComponentType<GlobalProps>[];
}

type Warn = (message: string) => void;

function byOrder<T extends { readonly order?: number }>(a: T, b: T): number {
  return (a.order ?? 100) - (b.order ?? 100);
}

function uniqueById<T extends { readonly id: string }>(items: T[], what: string, warn: Warn): T[] {
  const seen = new Set<string>();
  return items.filter((x) => {
    if (seen.has(x.id)) {
      warn(`duplicate ${what} id "${x.id}" ignored`);
      return false;
    }
    seen.add(x.id);
    return true;
  });
}

/** The directory name in a glob key such as `../features/timeline/index.ts`. */
export function directoryOf(path: string): string {
  const parts = path.split("/");
  return parts[parts.length - 2] ?? "";
}

/**
 * Builds the registry from feature modules keyed by path. Exported for tests; the app uses
 * `registry` below.
 */
export function buildRegistry(
  modules: Readonly<Record<string, { readonly feature?: Feature }>>,
  warn: Warn = (m) => console.warn(`[agentcode features] ${m}`),
): Registry {
  const features: Feature[] = [];
  for (const path of Object.keys(modules).sort()) {
    const dir = directoryOf(path);
    const f = modules[path]?.feature;
    if (f === undefined) {
      warn(`${path} does not export \`feature\``);
      continue;
    }
    if (f.id !== dir) {
      warn(`${path}: feature id "${f.id}" must equal its directory name "${dir}"`);
      continue;
    }
    features.push(f);
  }

  const slots: { -readonly [K in keyof SessionSlots]?: ComponentType<SessionFeatureProps> } = {};
  const slotFrom: Partial<Record<keyof SessionSlots, string>> = {};
  for (const f of features) {
    for (const key of Object.keys(SLOT_OWNERS) as (keyof SessionSlots)[]) {
      const component = f.session?.[key];
      if (component === undefined) continue;
      const held = slotFrom[key];
      if (held !== undefined) {
        const owner = SLOT_OWNERS[key];
        if (f.id !== owner) {
          warn(`slot "${key}" is filled by "${held}"; "${f.id}" is ignored`);
          continue;
        }
        warn(`slot "${key}" taken over by its owner "${f.id}" from "${held}"`);
      }
      slots[key] = component;
      slotFrom[key] = f.id;
    }
  }

  const routes: RouteContribution[] = [];
  for (const f of features) {
    for (const r of f.routes ?? []) {
      const path = r.path.startsWith("/") ? r.path : `/${r.path}`;
      if (path === "/" || RESERVED_PREFIXES.some((p) => path.startsWith(p))) {
        warn(`route "${r.path}" of "${f.id}" uses a reserved path`);
        continue;
      }
      if (routes.some((x) => x.path === path)) {
        warn(`route "${path}" of "${f.id}" is already taken`);
        continue;
      }
      routes.push({ ...r, path });
    }
  }

  const all = <T>(pick: (f: Feature) => readonly T[] | undefined): T[] =>
    features.flatMap((f) => [...(pick(f) ?? [])]);

  return {
    features,
    slots,
    tabs: uniqueById(
      all((f) => f.session?.tabs),
      "session tab",
      warn,
    ).sort(byOrder),
    headerActions: uniqueById(
      all((f) => f.session?.headerActions),
      "header action",
      warn,
    ).sort(byOrder),
    routes,
    settings: uniqueById(
      all((f) => f.settings),
      "settings page",
      warn,
    ).sort(byOrder),
    sidebar: uniqueById(
      all((f) => f.sidebar),
      "sidebar action",
      warn,
    ).sort(byOrder),
    global: all((f) => f.global),
  };
}

/** The features of this build. */
export function loadRegistry(): Registry {
  const modules = import.meta.glob<{ feature?: Feature }>("../features/*/index.{ts,tsx}", {
    eager: true,
  });
  return buildRegistry(modules);
}
