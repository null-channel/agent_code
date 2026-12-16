// The conversation's Vim keys (docs/keyboard.md 3.3 and 6). The timeline is virtualised, so
// it supplies its own rows to the engine (`useRowModel`): `j` `k` `gg` `G` and counts move
// through every row of the session, drawn or not. Bringing a row into view writes the
// scroller's `scrollTop` (VirtualListHandle.revealIndex), so following the stream, the
// anchoring and loading older items keep working. The cursor's row is kept mounted by the
// list (`keepMounted`), so the focus stays on it while it is scrolled away.
//
// A session opens with the cursor on its last row. While the keys are off nothing here acts.

import type { SessionView } from "@agentcode/client";
import { type RefObject, useEffect, useMemo, useRef } from "react";
import type { VirtualListHandle } from "../../common";
import {
  type KeyContext,
  type RowModel,
  useKeyEngine,
  useKeys,
  useKeysEnabled,
  useRowModel,
} from "../../common/hooks/keys";
import { CONVERSATION_KEYS, drawnRow, focusIsFree, nextFrame, waitFor } from "./conversation-keys";
import { copyText, cursorIndex, foldOf, setAllFolds } from "./cursor-rows";
import type { ListRow } from "./RowView";
import type { ToggleStore } from "./state";

export interface ConversationKeysOptions {
  readonly pane: RefObject<HTMLElement | null>;
  readonly list: RefObject<VirtualListHandle | null>;
  readonly rows: readonly ListRow[];
  readonly view: SessionView;
  readonly toggles: ToggleStore;
  readonly setUndoneOpen: (turnId: string, open: boolean) => void;
  readonly setAllUndone: (open: boolean) => void;
  readonly loadOlder: () => void;
}

/** Binds the conversation's keys; returns what the list keeps mounted (the cursor's row). */
export function useConversationKeys(o: ConversationKeysOptions): () => string | null {
  const enabled = useKeysEnabled();
  const keys = useKeyEngine();
  const index = useMemo(() => cursorIndex(o.rows, o.view), [o.rows, o.view]);
  const cursor = useRef<string | null>(null);
  const { pane, list } = o;

  // The cursor's row: the row holding the focus, followed as it moves.
  useEffect(() => {
    const el = pane.current;
    if (el === null || !enabled) return;
    const onFocus = (e: FocusEvent) => {
      const row = (e.target as HTMLElement | null)?.closest?.("[data-keys-row]");
      if (row instanceof HTMLElement && el.contains(row)) {
        cursor.current = row.getAttribute("data-keys-row");
      }
    };
    el.addEventListener("focusin", onFocus);
    return () => el.removeEventListener("focusin", onFocus);
  }, [pane, enabled]);

  /** Makes the row exist and be in view; its element once drawn. */
  const reveal = (id: string): HTMLElement | null | Promise<HTMLElement | null> => {
    const handle = list.current;
    const at = handle?.indexOf(id) ?? -1;
    if (at >= 0) handle?.revealIndex(at);
    const drawn = drawnRow(pane.current, id);
    if (drawn !== null) return drawn;
    if (at < 0) return null;
    // Kept mounted from now on, so it stays once drawn.
    cursor.current = id;
    return waitFor(() => drawnRow(pane.current, id));
  };

  /** Puts the cursor on the row: in view, then the focus. */
  const goTo = async (id: string | null): Promise<boolean> => {
    if (id === null) return false;
    const el = await reveal(id);
    if (el === null) return false;
    cursor.current = id;
    keys.focusRow(el);
    return true;
  };

  const model: RowModel | null = enabled
    ? {
        step: (from, n) => {
          const rows = index.rows;
          if (rows.length === 0) return null;
          const at = index.at.get(from);
          const next = at === undefined ? rows.length - 1 : at + n;
          return rows[Math.max(0, Math.min(rows.length - 1, next))]?.key ?? null;
        },
        first: () => index.rows[0]?.key ?? null,
        last: () => index.rows.at(-1)?.key ?? null,
        numbered: (n) => headerKey(n),
        reveal,
      }
    : null;
  useRowModel(pane, model);

  /** The header row of turn `n` (as people count, from 1). */
  const headerKey = (n: number): string | null => {
    const at = index.headers.get(n - 1);
    return at === undefined ? null : (index.rows[at]?.key ?? null);
  };

  /** Goes to turn `n`, or says why it cannot. */
  const goToTurn = (n: number, say: (text: string) => void) => {
    const key = headerKey(n);
    if (key !== null) {
      void goTo(key);
      return;
    }
    const first = o.view.turns[0]?.turn.index;
    if (o.view.hasOlder && first !== undefined && n - 1 < first) {
      say(`Turn ${n} is older than what is loaded`);
    } else say(`No turn ${n}`);
  };

  const rowOf = (row: HTMLElement | null) => {
    const id = row?.getAttribute("data-keys-row");
    const at = id == null ? undefined : index.at.get(id);
    return at === undefined ? null : { at, entry: index.rows[at] };
  };

  /** The header `count` turns after (or before) the row at `at`. */
  const turnStep = (at: number, count: number, down: boolean): string | null => {
    const rows = index.rows;
    let found: string | null = null;
    let left = count;
    if (down) {
      for (let i = at + 1; i < rows.length && left > 0; i++) {
        if (rows[i]?.row.type === "turn") {
          found = rows[i]?.key ?? null;
          left--;
        }
      }
    } else {
      for (let i = at - 1; i >= 0 && left > 0; i--) {
        if (rows[i]?.row.type === "turn") {
          found = rows[i]?.key ?? null;
          left--;
        }
      }
    }
    return found;
  };

  const foldState = { toggles: o.toggles, setUndoneOpen: o.setUndoneOpen };
  const fold = (row: HTMLElement | null, to: "toggle" | "open" | "close"): boolean => {
    const entry = rowOf(row)?.entry;
    const f = entry === undefined ? null : foldOf(entry.row, foldState);
    if (f === null) return false;
    f.set(to === "toggle" ? !f.open : to === "open");
    return true;
  };

  /** `G` and leaving the prompt with Esc: follow the end and focus the last row. */
  const toLatest = async () => {
    const id = index.rows.at(-1)?.key;
    if (id === undefined) return;
    const from = document.activeElement;
    list.current?.scrollToEnd();
    // Revealing a tall reply by index would scroll back up to its start.
    const row = await waitFor(() => drawnRow(pane.current, id));
    if (row !== null && document.activeElement === from) keys.focusRow(row);
  };
  const goToEndOrTurn = ({ count, say }: KeyContext) =>
    count === null ? toLatest() : goToTurn(count, say);

  useKeys(
    CONVERSATION_KEYS,
    {
      keys: {
        "]]": ({ row, count }) => {
          const at = rowOf(row)?.at ?? -1;
          void goTo(turnStep(at, count ?? 1, true));
        },
        "[[": ({ row, count }) => {
          const at = rowOf(row)?.at ?? index.rows.length;
          void goTo(turnStep(at, count ?? 1, false));
        },
        G: goToEndOrTurn,
        "<CR>": ({ row }) => fold(row, "toggle"),
        // Rows without anything to open take the key and do nothing.
        za: ({ row }) => void fold(row, "toggle"),
        zo: ({ row }) => void fold(row, "open"),
        zc: ({ row }) => void fold(row, "close"),
        zR: () => setAllFolds(index, { ...foldState, setAllUndone: o.setAllUndone }, true),
        zM: () => setAllFolds(index, { ...foldState, setAllUndone: o.setAllUndone }, false),
        gO: ({ say }) => {
          if (o.view.hasOlder) o.loadOlder();
          else say("Nothing older to load");
        },
        gd: ({ row, say }) => {
          const turn = rowOf(row)?.entry?.turn ?? null;
          if (turn === null) say("This row belongs to no turn");
          else keys.run(`diff ${turn + 1}`);
        },
        gx: ({ row, say }) => {
          const links =
            row === null ? [] : Array.from(row.querySelectorAll<HTMLElement>("a[href]"));
          if (links.length === 0) say("No link here");
          else if (links.length === 1) links[0]?.click();
          else keys.hint(links);
        },
        yy: ({ row, say }) => {
          const entry = rowOf(row)?.entry;
          const text = entry === undefined ? null : copyText(entry.row);
          if (text === null) return false;
          const clip = typeof navigator !== "undefined" ? navigator.clipboard : undefined;
          if (clip === undefined) {
            say("Cannot copy here", { error: true });
            return true;
          }
          clip.writeText(text).then(
            () => say("Copied"),
            () => say("Cannot copy here", { error: true }),
          );
          return true;
        },
      },
    },
    { scope: pane, enabled },
  );
  useKeys(
    CONVERSATION_KEYS,
    {
      commands: {
        latest: toLatest,
        "<number>": ({ args, say }) => goToTurn(Number(args), say),
      },
    },
    { enabled },
  );

  // A session opens with the cursor on its last row, once the frame has settled the focus
  // after the route change (the main area). An empty session opens in the prompt instead
  // (the composer does that).
  const latest = useRef({ goTo, last: index.rows.at(-1)?.key ?? null });
  latest.current = { goTo, last: index.rows.at(-1)?.key ?? null };
  const placed = useRef(false);
  useEffect(() => {
    if (placed.current || !enabled) return;
    let live = true;
    void nextFrame().then(() => {
      if (!live || placed.current) return;
      placed.current = true;
      const { goTo: go, last } = latest.current;
      if (last !== null && focusIsFree()) void go(last);
    });
    return () => {
      live = false;
    };
  }, [enabled]);

  return () => cursor.current;
}
