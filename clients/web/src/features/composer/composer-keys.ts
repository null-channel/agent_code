// The prompt's Vim keys (docs/keyboard.md 3.5) and commands (3.10): `ga`, `:attach`,
// `:attachments`. The keys typed in the prompt itself (Ctrl-s, Ctrl-p, Ctrl-n, Ctrl-c) are
// the prompt's own (prompt-keys.ts): the engine leaves a text field's keys alone. With the
// Vim keys on the prompt is a Vim editor (common/editor): Esc is its NORMAL mode, and Esc
// there leaves the field for the latest item in the conversation.
//
// A session with nothing in it yet opens in the prompt.

import type { SessionView } from "@agentcode/client";
import { type RefObject, useEffect, useRef } from "react";
import { routeFocusesMain } from "../../common";
import { defineKeys, useKeyEngine, useKeys, useKeysEnabled } from "../../common/hooks/keys";
import type { Draft } from "../../common/prompt/draft";

export const PROMPT_KEYS = defineKeys({
  section: "Prompt",
  keys: {
    // Typed in the prompt; listed here for the help. The editor's own keys (Esc, Enter,
    // Ctrl-s, Vim's) are in its section (common/editor/keys.ts).
    "<C-p>": "In the prompt: the previous prompt from the history",
    // A browser keeps Ctrl-n for itself; Ctrl-j does the same there.
    "<C-n>": { help: "In the prompt: the next prompt from the history", browser: true },
    "<C-k>": "In the prompt: the previous prompt from the history",
    "<C-j>": "In the prompt: the next prompt from the history",
    "<C-c>": "In the prompt's NORMAL: stop the running turn",
    ga: "Remove the attachments (in the prompt's NORMAL too)",
  },
  commands: {
    attach: "Choose images to attach",
    attachments: "Remove what is attached",
  },
});

/** Whether a draft has anything attached: images, or files mentioned. */
function hasAttachments(d: Draft): boolean {
  return d.images.length > 0 || d.mentions.length > 0;
}

export interface ComposerKeysOptions {
  readonly box: RefObject<{ focus(): void } | null>;
  readonly draft: Draft;
  /** Removes every image and mentioned file. */
  readonly clearAttachments: () => void;
  /** Opens the file picker, or null when the agent takes no images. */
  readonly attach: (() => void) | null;
  readonly view: SessionView;
}

/** Whether nothing has happened in the session yet. */
function isEmptySession(view: SessionView): boolean {
  return view.turns.length === 0 && view.orphans.length === 0 && !view.hasOlder;
}

/** Binds the prompt's keys; returns what `ga` does, for the prompt editor's NORMAL mode. */
export function useComposerKeys(o: ComposerKeysOptions): { removeAttachments: () => void } {
  const enabled = useKeysEnabled();
  const keys = useKeyEngine();
  const removeAll = (say: (text: string) => void) => {
    if (!hasAttachments(o.draft)) {
      say("Nothing is attached");
      return;
    }
    o.clearAttachments();
    say("Attachments removed");
  };
  useKeys(
    PROMPT_KEYS,
    {
      keys: { ga: ({ say }) => removeAll(say) },
      commands: {
        attach: ({ say }) => {
          if (o.attach === null) say("This agent does not accept images", { error: true });
          else o.attach();
        },
        attachments: ({ say }) => removeAll(say),
      },
    },
    { enabled },
  );

  // A new session, with nothing in it yet, opens in the prompt (with the keys off, as
  // before: the focus stays where the frame put it).
  const empty = useRef(isEmptySession(o.view));
  empty.current = isEmptySession(o.view);
  const placed = useRef(false);
  const { box } = o;
  useEffect(() => {
    if (placed.current || !enabled) return;
    let live = true;
    const frame = () => {
      if (!live || placed.current) return;
      placed.current = true;
      const active = document.activeElement;
      const free =
        active === null ||
        active === document.body ||
        (active instanceof HTMLElement && active.hasAttribute("data-main-area"));
      if (empty.current && free && !routeFocusesMain()) box.current?.focus();
    };
    if (typeof requestAnimationFrame === "function") requestAnimationFrame(frame);
    else setTimeout(frame, 16);
    return () => {
      live = false;
    };
  }, [enabled, box]);
  return { removeAttachments: () => removeAll(keys.say) };
}
