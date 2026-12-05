// The prompt history, kept in this browser's local storage only. Storage may be
// unavailable (private mode, a full quota); then nothing is kept.

import { useState } from "react";

const HISTORY_KEY = "agentcode.web.composer.history.v1";
const HISTORY_LIMIT = 100;

function read(key: string): string | null {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

function write(key: string, value: string): void {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    // Not kept: the history then lasts only as long as this page.
  }
}

/** Sent prompts, oldest first. */
export function loadHistory(): string[] {
  const raw = read(HISTORY_KEY);
  if (raw === null) return [];
  try {
    const parsed: unknown = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}

/** Adds a sent prompt to the history (a repeat of the latest is not added twice). */
export function pushHistory(prompt: string): void {
  const text = prompt.trim();
  if (text === "") return;
  const list = loadHistory();
  if (list[list.length - 1] === text) return;
  list.push(text);
  write(HISTORY_KEY, JSON.stringify(list.slice(-HISTORY_LIMIT)));
}

interface Browsing {
  /** Sent prompts, oldest first, as loaded when browsing began. */
  readonly list: readonly string[];
  /** The entry shown, or null when not browsing. */
  readonly index: number | null;
  /** The text typed before browsing began, restored after the newest entry. */
  readonly saved: string;
}

const IDLE: Browsing = { list: [], index: null, saved: "" };

/**
 * Stepping through the history in a prompt holding `text`: `show` puts an entry (or the text
 * typed before) in the prompt with the caret at the given offset.
 */
export function useHistoryBrowse(text: string, show: (text: string, caret: number) => void) {
  const [state, setState] = useState<Browsing>(IDLE);
  const browse = (direction: -1 | 1) => {
    const list = state.index === null ? loadHistory() : state.list;
    if (list.length === 0) return;
    const saved = state.index === null ? text : state.saved;
    const current = state.index ?? list.length;
    const next = current + direction;
    if (next < 0) return;
    if (next >= list.length) {
      setState(IDLE);
      show(saved, saved.length);
      return;
    }
    const entry = list[next] ?? "";
    setState({ list, index: next, saved });
    show(entry, direction < 0 ? 0 : entry.length);
  };
  return {
    browsing: state.index !== null,
    browse,
    /** Stops browsing: the prompt was edited or sent. */
    reset: () => setState(IDLE),
  };
}
