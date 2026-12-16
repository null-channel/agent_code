// The session switcher (`gs`, `:sessions [text]`): a text field over every session, the
// latest updated first. Typing filters; the arrows, Ctrl-j Ctrl-k and Ctrl-n Ctrl-p move;
// Enter opens the highlighted session (the first one unless another was chosen).

import { useEffect, useId, useMemo, useRef, useState } from "react";
import { cx } from "../../common/components/cx";
import { Dialog } from "../../common/components/Dialog";
import { inputClass } from "../../common/components/Field";
import { useServerView } from "../../common/hooks/app";
import { useKeysEnabled } from "../../common/hooks/keys";
import { pickerStep, stepIndex } from "../../common/hooks/picker";
import { Revealed } from "../../common/text/Revealed";
import { navigate, pathOf } from "../router";
import { SessionDot } from "../session/SessionDot";
import { useChatProjects } from "../sidebar/chat-projects";
import { filterEntries, switcherEntries } from "./sessions";

export interface SessionSwitcherProps {
  /** What the field starts with. */
  readonly initial: string;
  readonly onClose: () => void;
}

export function SessionSwitcher({ initial, onClose }: SessionSwitcherProps) {
  const view = useServerView();
  const { index: chats } = useChatProjects();
  const vimKeys = useKeysEnabled();
  const ids = useId();
  const listId = `${ids}-list`;
  const [query, setQuery] = useState(initial);
  const [active, setActive] = useState(0);
  const all = useMemo(() => switcherEntries(view, chats), [view, chats]);
  const shown = useMemo(() => filterEntries(all, query), [all, query]);
  const at = shown.length === 0 ? -1 : Math.min(active, shown.length - 1);
  const list = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (at < 0) return;
    list.current
      ?.querySelector<HTMLElement>(`#${CSS.escape(`${listId}-${at}`)}`)
      ?.scrollIntoView?.({ block: "nearest" });
  }, [at, listId]);

  const open = (index: number) => {
    const entry = shown[index];
    if (entry === undefined) return;
    onClose();
    navigate(pathOf("s", entry.session.id));
  };

  return (
    <Dialog open onClose={onClose} title="Sessions">
      <div className="flex flex-col gap-2">
        <input
          type="text"
          role="combobox"
          aria-label="Find a session"
          aria-expanded
          aria-controls={listId}
          aria-autocomplete="list"
          aria-activedescendant={at >= 0 ? `${listId}-${at}` : undefined}
          autoComplete="off"
          spellCheck={false}
          className={inputClass}
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setActive(0);
          }}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return;
            const step = pickerStep(e, vimKeys);
            if (step !== null) {
              e.preventDefault();
              setActive(stepIndex(at, shown.length, step));
            } else if (e.key === "Enter" && !e.shiftKey && !e.ctrlKey && !e.altKey) {
              e.preventDefault();
              open(at);
            }
          }}
        />
        {shown.length === 0 ? (
          <p className="px-1 text-sm text-muted">
            {all.length === 0 ? "No sessions yet." : "Nothing matches."}
          </p>
        ) : (
          <div
            ref={list}
            id={listId}
            role="listbox"
            aria-label="Sessions"
            className="flex max-h-80 flex-col overflow-y-auto"
          >
            {shown.map((e, i) => (
              // biome-ignore lint/a11y/useKeyWithClickEvents: the keys are the field's; an option never has the focus.
              <div
                key={e.session.id}
                id={`${listId}-${i}`}
                role="option"
                tabIndex={-1}
                aria-selected={i === at}
                data-session-id={e.session.id}
                className={cx(
                  "flex cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-sm",
                  i === at ? "bg-raised" : "hover:bg-raised",
                )}
                onMouseDown={(ev) => ev.preventDefault()}
                onClick={() => open(i)}
              >
                <SessionDot session={e.session} />
                <span className="min-w-0 flex-1 truncate">
                  <Revealed text={e.title} />
                </span>
                <span className="shrink-0 truncate text-xs text-muted">
                  <Revealed exact text={e.project} /> · <Revealed exact text={e.agent} />
                </span>
              </div>
            ))}
          </div>
        )}
      </div>
    </Dialog>
  );
}
