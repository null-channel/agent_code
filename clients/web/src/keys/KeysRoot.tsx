// Mounted once by the app: attaches the engine to the window with its own keys while the
// app is mounted, and draws hint mode's labels and the help. (The bottom line is drawn by
// the frame.)

import { useEffect } from "react";
import { createPortal } from "react-dom";
import { matchPath, navigate } from "../app/router";
import { settingsPages } from "../app/settings/SettingsRoute";
import { useApp, useStore } from "../common/hooks/app";
import { installBuiltins } from "./builtin";
import type { KeyEngine } from "./engine";
import { HelpDialog } from "./HelpDialog";

function HintLayer({ engine }: { readonly engine: KeyEngine }) {
  const hint = useStore(engine.ui).hint;
  const on = hint !== null;
  // The labels are placed once: anything that moves the page ends hint mode.
  useEffect(() => {
    if (!on) return;
    const cancel = () => engine.cancelHint();
    window.addEventListener("scroll", cancel, true);
    window.addEventListener("resize", cancel);
    return () => {
      window.removeEventListener("scroll", cancel, true);
      window.removeEventListener("resize", cancel);
    };
  }, [on, engine]);
  if (hint === null) return null;
  return createPortal(
    <div className="pointer-events-none fixed inset-0 z-[60]" data-testid="hint-layer">
      {hint.targets
        .filter((t) => t.label.startsWith(hint.typed))
        .map((t) => (
          <span
            key={t.label}
            className="absolute rounded bg-warn px-1 font-mono text-xs font-semibold text-bg uppercase shadow"
            style={{ top: t.top, left: t.left }}
            data-hint-label={t.label}
          >
            <span className="opacity-60">{t.label.slice(0, hint.typed.length)}</span>
            {t.label.slice(hint.typed.length)}
          </span>
        ))}
    </div>,
    document.body,
  );
}

export function KeysRoot({ desktop }: { readonly desktop: boolean }) {
  const services = useApp();
  const { keys, theme, registry } = services;
  useEffect(() => {
    const detach = keys.attach(window);
    const remove = installBuiltins(keys, {
      navigate,
      theme,
      settingsPages: () => settingsPages(registry.settings),
      hasRoute: (path) => registry.routes.some((r) => matchPath(r.path, path) !== null),
      desktop,
    });
    return () => {
      remove();
      detach();
    };
  }, [keys, theme, registry, desktop]);
  return (
    <>
      <HintLayer engine={keys} />
      <HelpDialog engine={keys} />
    </>
  );
}
