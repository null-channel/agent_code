// A text field for a directory on the server's machine that suggests directories as you type
// (`project/browse`), with the keys of a shell's completion menu:
//
// - Down and Up move through the suggestions, from the field to the first and past the last
//   back to none. Nothing is highlighted until you move, so Enter keeps its meaning. With the
//   Vim keys on, Ctrl-j and Ctrl-n move down and Ctrl-k and Ctrl-p up as well.
// - Enter takes the highlighted suggestion; with none highlighted it does what the form does.
// - Tab takes the highlighted suggestion; with none, it extends the typed name as far as all
//   suggestions agree, and takes the only one left. With nothing to complete it moves the
//   focus on as always (the field never keeps it); Shift+Tab always moves it back.
// - Taking a suggestion puts its name after the last `/`, adds a `/`, and asks for the next
//   level at once.
// - Escape closes an open list (and goes no further, so a dialog stays open); typing opens it.
//
// Against a server that cannot answer (older, or a read-only client) it is a plain field, and
// so it is while `suggest` is false (the new-project field, holding a name or a URL).
// `machineId` lists the directories of that computer instead of the server's own.

import { projectMachine } from "@agentcode/client";
import type { DirectoryEntry, MachineId } from "@agentcode/protocol";
import {
  type FocusEvent,
  type InputHTMLAttributes,
  type KeyboardEvent,
  type ReactNode,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
} from "react";
import { useServerView } from "../hooks/app";
import { useKeysEnabled } from "../hooks/keys";
import { pickerStep } from "../hooks/picker";
import { cx } from "./cx";
import { inputClass } from "./Field";
import { useDirectorySuggestions } from "./PathFieldBrowse";
import { PathFieldList, pathOptionId } from "./PathFieldList";
import { useHideAfterPointer } from "./PathFieldPointer";
import { completeTab, effectivePath, takeEntry, withoutSlash } from "./PathFieldText";

export interface PathFieldProps
  extends Omit<InputHTMLAttributes<HTMLInputElement>, "value" | "onChange" | "type" | "role"> {
  readonly label: string;
  readonly hint?: ReactNode;
  readonly error?: string | null;
  readonly value: string;
  /** The new text: typed, or completed from a suggestion. */
  readonly onValueChange: (value: string) => void;
  /** Suggest directories (default true); false makes it a plain field for now. */
  readonly suggest?: boolean;
  /** The computer whose directories are suggested; absent or null for the server's own. */
  readonly machineId?: MachineId | null;
}

/** What the screen reader hears once an answer settles: the count, not every key. */
function countText(n: number, truncated: boolean): string {
  if (n === 0) return "No matching directories";
  const count = n === 1 ? "1 directory" : `${n} directories`;
  return truncated ? `${count} shown, more match` : count;
}

export function PathField({
  label,
  hint,
  error,
  value,
  onValueChange,
  id,
  className,
  onKeyDown,
  onFocus,
  onBlur,
  suggest = true,
  machineId = null,
  ...rest
}: PathFieldProps) {
  const auto = useId();
  const fieldId = id ?? auto;
  const listId = `${fieldId}-list`;
  const input = useRef<HTMLInputElement>(null);
  const [focused, setFocused] = useState(false);
  const [open, setOpen] = useState(true);
  const [activePath, setActivePath] = useState<string | null>(null);
  /** Tab was pressed while the answer for this text was on its way: complete when it comes. */
  const [tabWaiting, setTabWaiting] = useState<string | null>(null);
  const immediate = useRef(false);
  const s = useDirectorySuggestions(value, focused && suggest, immediate, machineId);
  const vimKeys = useKeysEnabled();
  const asked = effectivePath(value);

  const { projects: known } = useServerView();
  const projects = useMemo(
    () =>
      new Set(
        known.filter((p) => projectMachine(p) === machineId).map((p) => withoutSlash(p.root)),
      ),
    [known, machineId],
  );

  const shown = focused && open && s.entries.length > 0;
  const active = activePath === null ? -1 : s.entries.findIndex((e) => e.path === activePath);
  const activeEntry = shown && active >= 0 ? s.entries[active] : undefined;

  const change = (next: string) => {
    immediate.current = true;
    setOpen(true);
    setActivePath(null);
    setTabWaiting(null);
    onValueChange(next);
  };
  const take = (entry: DirectoryEntry) => {
    change(takeEntry(value, entry));
    input.current?.focus();
  };

  // Tab pressed before the answer came: complete with it once it is here.
  useEffect(() => {
    if (tabWaiting === null || tabWaiting !== asked || !s.current) return;
    setTabWaiting(null);
    const next = s.truncated ? null : completeTab(value, s.entries);
    if (next !== null) change(next);
  });

  const hide = useHideAfterPointer(focused, input, () => setFocused(false));

  const onKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.nativeEvent.isComposing) return;
    const n = s.entries.length;
    const plain = !e.altKey && !e.ctrlKey && !e.metaKey;
    const step = pickerStep(e, vimKeys);
    if (step === 1 && n > 0 && focused) {
      e.preventDefault();
      if (!open) {
        setOpen(true);
        return;
      }
      setActivePath(active + 1 >= n ? null : (s.entries[active + 1]?.path ?? null));
      return;
    }
    if (step === -1 && shown) {
      e.preventDefault();
      const at = active < 0 ? n - 1 : active - 1;
      setActivePath(at < 0 ? null : (s.entries[at]?.path ?? null));
      return;
    }
    if (e.key === "Enter" && activeEntry !== undefined) {
      e.preventDefault();
      take(activeEntry);
      return;
    }
    if (e.key === "Escape" && shown) {
      e.preventDefault();
      setOpen(false);
      setActivePath(null);
      return;
    }
    if (e.key === "Tab" && plain && !e.shiftKey && !e.defaultPrevented && s.available) {
      if (activeEntry !== undefined) {
        e.preventDefault();
        take(activeEntry);
        return;
      }
      if (s.pending && !s.current) {
        // Typed faster than the pause: ask now and complete with the answer. Once only, so a
        // server that does not answer cannot keep the focus here.
        if (tabWaiting !== asked) {
          e.preventDefault();
          setTabWaiting(asked);
          s.askNow();
          return;
        }
      } else if (s.current && !s.truncated) {
        const next = completeTab(value, s.entries);
        if (next !== null) {
          e.preventDefault();
          change(next);
          return;
        }
      }
    }
    onKeyDown?.(e);
  };

  // Announced politely once an answer for what is typed has settled.
  const announce = focused && open && s.current ? countText(s.entries.length, s.truncated) : "";

  const describedBy =
    [
      s.notAPath && focused ? `${fieldId}-path-hint` : null,
      hint !== undefined ? `${fieldId}-hint` : null,
    ]
      .filter((x) => x !== null)
      .join(" ") || undefined;

  return (
    <div className="flex min-w-0 flex-col gap-1">
      <label htmlFor={fieldId} className="text-sm font-medium">
        {label}
      </label>
      <input
        ref={input}
        id={fieldId}
        type="text"
        role="combobox"
        aria-expanded={shown}
        aria-controls={shown ? listId : undefined}
        aria-autocomplete="list"
        aria-activedescendant={activeEntry !== undefined ? pathOptionId(listId, active) : undefined}
        aria-invalid={error !== undefined && error !== null ? true : undefined}
        aria-describedby={describedBy}
        className={cx(inputClass, className)}
        spellCheck={false}
        autoComplete="off"
        autoCapitalize="off"
        autoCorrect="off"
        {...rest}
        value={value}
        onChange={(e) => {
          setOpen(true);
          setActivePath(null);
          setTabWaiting(null);
          onValueChange(e.target.value);
        }}
        onKeyDown={onKey}
        onFocus={(e: FocusEvent<HTMLInputElement>) => {
          if (!focused) immediate.current = true;
          hide.cancel();
          setFocused(true);
          setOpen(true);
          onFocus?.(e);
        }}
        onBlur={(e: FocusEvent<HTMLInputElement>) => {
          setActivePath(null);
          setTabWaiting(null);
          hide.onBlur();
          onBlur?.(e);
        }}
      />
      {shown ? (
        <PathFieldList
          id={listId}
          label={`${label}: suggestions`}
          entries={s.entries}
          active={active}
          truncated={s.truncated}
          projects={projects}
          onTake={take}
        />
      ) : null}
      {s.notAPath && focused ? (
        <p id={`${fieldId}-path-hint`} className="text-xs text-muted">
          Start with / or ~/
        </p>
      ) : null}
      <span className="sr-only" aria-live="polite">
        {announce}
      </span>
      {hint !== undefined ? (
        <p id={`${fieldId}-hint`} className="text-xs text-muted">
          {hint}
        </p>
      ) : null}
      {error !== undefined && error !== null ? (
        <p
          id={`${fieldId}-error`}
          role="alert"
          className="text-xs break-words whitespace-pre-wrap text-danger"
        >
          {error}
        </p>
      ) : null}
    </div>
  );
}
