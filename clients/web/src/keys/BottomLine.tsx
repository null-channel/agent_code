// The bottom line: one thin line along the bottom of the window (docs/keyboard.md 5). At its
// left the mode and the keys typed so far, then a short message; at its right a slot a view
// fills (the session's usage strip). `:` turns its left part into the command line. It never
// lists keys; the list of what can follow a prefix shows above it only when switched on.
// With the Vim keys off it is not drawn at all.

import { useCallback } from "react";
import { cx } from "../common/components/cx";
import { useApp, useStore } from "../common/hooks/app";
import { CommandLine } from "./CommandLine";
import type { KeyEngine } from "./engine";

function WhichKey({ list }: { readonly list: readonly { keys: string; help: string }[] }) {
  if (list.length === 0) return null;
  return (
    <ul
      className="absolute bottom-full left-0 z-30 flex max-h-[40vh] min-w-56 flex-col overflow-y-auto rounded-tr-md border-t border-r border-line bg-surface px-2 py-1 shadow-lg"
      data-testid="which-key"
    >
      {list.map((e) => (
        <li key={e.keys} className="flex gap-3">
          <span className="w-10 shrink-0 font-mono text-fg">{e.keys}</span>
          <span className="truncate">{e.help}</span>
        </li>
      ))}
    </ul>
  );
}

function Status({ engine }: { readonly engine: KeyEngine }) {
  const mode = useStore(engine.mode);
  const fieldMode = useStore(engine.fieldMode);
  const ui = useStore(engine.ui);
  if (ui.command !== null) return <CommandLine engine={engine} state={ui.command} />;
  return (
    // As wide as what it says (a long message is cut short); the slot has the rest.
    <div className="flex max-w-[70%] min-w-0 shrink-0 items-center gap-3">
      <span className="shrink-0 font-mono font-medium tracking-wide" data-testid="key-mode">
        {/* A text field with modes of its own (the prompt as a Vim editor) says which. */}
        {mode === "INSERT" && fieldMode !== null ? fieldMode : mode}
      </span>
      {ui.pending !== "" ? (
        <span className="shrink-0 font-mono text-fg" data-testid="key-pending">
          {ui.pending}
        </span>
      ) : null}
      <span
        aria-live="polite"
        className={cx("min-w-0 truncate", ui.message?.error === true && "text-danger")}
        data-testid="key-message"
      >
        {ui.message?.text ?? ""}
      </span>
      {ui.whichKey !== null ? <WhichKey list={ui.whichKey} /> : null}
    </div>
  );
}

export function BottomLine() {
  const { keys } = useApp();
  const settings = useStore(keys.settings);
  const command = useStore(keys.ui).command !== null;
  const setSlot = useCallback(
    (el: HTMLDivElement | null) => {
      keys.slot.set(el);
    },
    [keys],
  );
  if (!settings.enabled) return null;
  return (
    <div
      className="relative flex h-6 shrink-0 items-center gap-3 border-t border-line bg-surface px-2 text-xs text-muted"
      data-testid="bottom-line"
    >
      <Status engine={keys} />
      {/* Kept mounted while the command line is open, so what fills it keeps its state. */}
      <div
        ref={setSlot}
        hidden={command}
        className="flex min-w-0 flex-1 items-center justify-end"
        data-testid="bottom-line-slot"
      />
    </div>
  );
}
