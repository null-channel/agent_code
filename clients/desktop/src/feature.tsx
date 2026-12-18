// The desktop's additions to the web app, through its extension points: a component that
// turns session status changes into notifications and the waiting count, the dialog that
// shows a link's address before it is opened, the notice for a server an older version left
// running (which also binds the `:restart` command of the Vim keys), and a settings page for
// the local server, ssh servers and notifications. They read the desktop context, which
// `boot` provides around the app.

import {
  buildRegistry,
  defineFeature,
  type Feature,
  type GlobalProps,
  type Registry,
} from "@agentcode/web";
import { createContext, useContext, useEffect } from "react";
import { AttentionTracker } from "./attention";
import type { DesktopContext } from "./context";
import { LinkConfirm } from "./links";
import { OutdatedServer } from "./outdated";
import { DesktopSettings } from "./settings";
import { TelemetryQuestion } from "./telemetry";

/** The feature id; also its settings page's id (`#/settings/desktop`). */
export const DESKTOP_FEATURE_ID = "desktop";

/** Provided by `boot` around the web app. */
export const DesktopReactContext = createContext<DesktopContext | null>(null);

function useDesktop(): DesktopContext {
  const ctx = useContext(DesktopReactContext);
  if (ctx === null) throw new Error("the desktop context is missing");
  return ctx;
}

function AttentionWatcher({ connection }: GlobalProps) {
  const ctx = useDesktop();
  const client = connection?.client ?? null;
  useEffect(() => {
    if (client === null) return;
    const tracker = new AttentionTracker();
    let lastWaiting = -1;
    let lastRunning = false;
    // The feed's store itself rather than the rendered view, so a change that comes and
    // goes between two renders (a short turn: running, then idle) is still seen.
    const store = client.server();
    const check = () => {
      const server = ctx.services.servers.current();
      const view = store.getSnapshot();
      if (server === null || view.sync !== "synced") return;
      const { notes, waiting, running } = tracker.update(server.id, view.sessions);
      if (waiting !== lastWaiting || running !== lastRunning) {
        lastWaiting = waiting;
        lastRunning = running;
        ctx.host.invoke("set_attention", { waiting, running }).catch(() => {});
      }
      if (!ctx.prefs.getSnapshot().notifications) return;
      for (const note of notes) ctx.host.invoke("notify", { note }).catch(() => {});
    };
    check();
    const off = store.subscribe(check);
    return () => {
      off();
      client.releaseServer();
      ctx.host.invoke("set_attention", { waiting: 0, running: false }).catch(() => {});
    };
  }, [client, ctx]);
  return null;
}

function FirstLaunchQuestion({ connection }: GlobalProps) {
  return <TelemetryQuestion ctx={useDesktop()} connection={connection} />;
}

function OutdatedServerNotice({ connection }: GlobalProps) {
  return <OutdatedServer ctx={useDesktop()} connection={connection} />;
}

function LinkDialog() {
  return <LinkConfirm opener={useDesktop().links} />;
}

function DesktopSettingsPage() {
  return <DesktopSettings ctx={useDesktop()} />;
}

/** The desktop feature. */
export const desktopFeature: Feature = defineFeature({
  id: DESKTOP_FEATURE_ID,
  global: [AttentionWatcher, FirstLaunchQuestion, LinkDialog, OutdatedServerNotice],
  settings: [
    { id: DESKTOP_FEATURE_ID, title: "Desktop", order: 15, component: DesktopSettingsPage },
  ],
});

/** The web app's registry with the desktop feature added. */
export function withDesktopFeature(
  registry: Registry,
  feature: Feature = desktopFeature,
): Registry {
  const modules: Record<string, { feature: Feature }> = {};
  for (const f of registry.features) modules[`features/${f.id}/index.ts`] = { feature: f };
  modules[`features/${feature.id}/index.ts`] = { feature };
  const built = buildRegistry(modules);
  // Pages the app added to its registry outside any feature (Settings > Keyboard, where the
  // Vim keys are switched off) are kept: rebuilding from the features alone would drop them.
  const ids = new Set(built.settings.map((p) => p.id));
  const kept = registry.settings.filter((p) => !ids.has(p.id));
  if (kept.length === 0) return built;
  const settings = [...built.settings, ...kept].sort((a, b) => (a.order ?? 100) - (b.order ?? 100));
  return { ...built, settings };
}
