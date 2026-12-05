// The command line, drawn in place of the bottom line's left part while `:` is open: the
// field, and above it the completion list while Tab shows one.

import { useEffect, useId, useRef } from "react";
import { cx } from "../common/components/cx";
import type { CommandLineState } from "./command";
import type { KeyEngine } from "./engine";
import { tokenOf } from "./notation";

export function CommandLine({
  engine,
  state,
}: {
  readonly engine: KeyEngine;
  readonly state: CommandLineState;
}) {
  const input = useRef<HTMLInputElement>(null);
  const listId = useId();
  const back = useRef(0);
  useEffect(() => {
    input.current?.focus({ preventScroll: true });
  }, []);
  const completion = state.completion;

  const onKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    const native = e.nativeEvent;
    if (native.isComposing || native.keyCode === 229) return;
    const token = tokenOf(native);
    let handled = true;
    if (token === "<CR>") engine.runCommand();
    else if (token === "<Esc>") engine.escapeCommand();
    else if (token === "<Tab>") engine.completeCommand(e.shiftKey);
    else if (token === "<BS>" && state.text === "") engine.closeCommand();
    else if (token === "<Up>" || token === "<Down>") {
      const next = Math.max(0, back.current + (token === "<Up>" ? 1 : -1));
      const entry = next === 0 ? "" : engine.historyEntry(next);
      if (entry !== null) {
        back.current = next;
        engine.setCommandText(entry);
      }
    } else handled = false;
    if (handled) {
      e.preventDefault();
      e.stopPropagation();
    }
  };

  return (
    <div className="flex min-w-0 flex-1 items-center">
      {completion !== null ? (
        <ul
          id={listId}
          aria-label="Completions"
          className="absolute bottom-full left-0 flex max-w-full flex-wrap gap-x-1 border-t border-line bg-surface px-2 py-0.5"
          data-testid="command-completions"
        >
          {completion.items.map((item, i) => (
            <li
              key={item}
              aria-current={i === completion.index ? "true" : undefined}
              className={cx(
                "rounded px-1 font-mono",
                i === completion.index ? "bg-raised text-fg" : "text-muted",
              )}
            >
              {item}
            </li>
          ))}
        </ul>
      ) : null}
      <span className="font-mono text-fg" aria-hidden="true">
        :
      </span>
      <input
        ref={input}
        type="text"
        aria-label="Command"
        aria-describedby={completion !== null ? listId : undefined}
        autoComplete="off"
        spellCheck={false}
        className="min-w-0 flex-1 bg-transparent font-mono text-fg outline-none"
        value={state.text}
        onChange={(e) => {
          back.current = 0;
          engine.setCommandText(e.currentTarget.value);
        }}
        onKeyDown={onKeyDown}
        onBlur={() => {
          // Clicking elsewhere closes it, as Esc does.
          queueMicrotask(() => {
            if (document.activeElement !== input.current) engine.closeCommand(false);
          });
        }}
        data-testid="command-line"
      />
    </div>
  );
}
