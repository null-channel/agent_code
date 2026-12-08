// Completion while typing: `/command` at the start of the prompt from the commands the
// agent advertises, and `@path` anywhere from `fs/search` in the session's workspace.

import type { SessionId, SlashCommand } from "@agentcode/protocol";
import { useEffect, useMemo, useState } from "react";
import type { Call } from "../../extensions/types";
import { describeError } from "./errors";

/** The completion the caret is in: `@query` anywhere, or `/query` at the start of the prompt. */
export interface CompletionToken {
  readonly kind: "mention" | "command";
  /** The text after `@` or `/`. */
  readonly query: string;
  /** Where the token starts (the `@` or `/`). */
  readonly start: number;
  /** Where it ends (the caret). */
  readonly end: number;
}

/** Finds the completion token ending at `caret`, if any. */
export function completionAt(text: string, caret: number): CompletionToken | null {
  let start = caret;
  while (start > 0 && !/\s/.test(text[start - 1] ?? "")) start -= 1;
  const word = text.slice(start, caret);
  if (word.startsWith("@")) {
    return { kind: "mention", query: word.slice(1), start, end: caret };
  }
  if (word.startsWith("/") && start === 0) {
    return { kind: "command", query: word.slice(1), start, end: caret };
  }
  return null;
}

/** One entry in the completion list. */
export interface CompletionOption {
  readonly id: string;
  /** What is shown, and what replaces the token (followed by a space). */
  readonly label: string;
  /** For a mention, the path to send as a `file` block. */
  readonly path?: string;
  readonly detail?: string;
}

export interface CompletionState {
  readonly options: readonly CompletionOption[];
  /** A line to show instead of (or under) the options: searching, nothing found, an error. */
  readonly note: string | null;
}

const SEARCH_DELAY_MS = 120;
const SEARCH_LIMIT = 20;
const IDLE: CompletionState = { options: [], note: null };

/** The commands whose names start with `query`. */
export function matchCommands(
  commands: readonly SlashCommand[],
  query: string,
): CompletionOption[] {
  const q = query.toLowerCase();
  return commands
    .filter((c) => c.name.toLowerCase().startsWith(q))
    .map((c) => ({
      id: `cmd-${c.name}`,
      label: `/${c.name}`,
      ...(c.description !== undefined ? { detail: c.description } : {}),
    }));
}

/** The completion list for `token`: commands at once, files after a short pause. */
export function useCompletion(
  token: CompletionToken | null,
  commands: readonly SlashCommand[],
  call: Call,
  sessionId: SessionId,
): CompletionState {
  const kind = token?.kind ?? null;
  const query = token?.query ?? "";
  const commandState = useMemo<CompletionState>(() => {
    if (kind !== "command") return IDLE;
    return { options: matchCommands(commands, query), note: null };
  }, [kind, query, commands]);

  const [files, setFiles] = useState<CompletionState>(IDLE);
  useEffect(() => {
    if (kind !== "mention") {
      setFiles(IDLE);
      return;
    }
    if (query === "") {
      setFiles({ options: [], note: "Type to search the project's files" });
      return;
    }
    let live = true;
    // The previous query's matches are dropped: Enter or Tab must not pick a file that the
    // text typed since no longer matches.
    setFiles({ options: [], note: "Searching…" });
    const timer = setTimeout(() => {
      call("fs/search", { kind: "files", query, session_id: sessionId, limit: SEARCH_LIMIT })
        .then((result) => {
          if (!live) return;
          const options = result.matches.map((m) => ({
            id: `file-${m.path}`,
            label: `@${m.path}`,
            path: m.path,
          }));
          setFiles({
            options,
            note:
              options.length === 0
                ? "No matching files"
                : result.truncated
                  ? "More files match; keep typing"
                  : null,
          });
        })
        .catch((error: unknown) => {
          if (live) setFiles({ options: [], note: `File search failed: ${describeError(error)}` });
        });
    }, SEARCH_DELAY_MS);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [kind, query, call, sessionId]);

  return kind === "command" ? commandState : kind === "mention" ? files : IDLE;
}
