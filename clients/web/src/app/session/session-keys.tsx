// The session's own keys and commands (docs/keyboard.md 3.1 and 3.10), live on every tab of
// the session: `gt` `gT` between its tabs, `<C-c>` and `:stop` stop the running turn,
// `:model` `:effort` `:mode` `:config` change what the session offers. The commands of the
// conversation tab (`:respond`, `:attach`, `:attachments`, `:<number>`) work from the other
// tabs too: they go to the conversation and run there.

import type { SessionView } from "@agentcode/client";
import type { ConfigValue, Session } from "@agentcode/protocol";
import { type ReactNode, useEffect, useRef, useState } from "react";
import {
  type CommandContext,
  defineKeys,
  useKeyEngine,
  useKeys,
  useKeysEnabled,
} from "../../common/hooks/keys";
import type { Call } from "../../extensions/types";
import { navigate, pathOf } from "../router";
import { ConfirmDialog } from "./ConfirmDialog";
import {
  asksFirst,
  type ConfigTarget,
  configTargets,
  describeValue,
  effectText,
  MODE_KEY,
  parseValue,
  valueChoices,
} from "./config-commands";

export const SESSION_KEYS = defineKeys({
  section: "Session",
  keys: {
    gc: "Show or hide changes beside the conversation",
    gt: "Next tab of the session; 2gt goes to the second",
    gT: "Previous tab of the session",
    "<C-c>": "Stop the running turn (with text selected it copies, as always)",
  },
  commands: {
    stop: "Stop the running turn",
    model: { args: "[value]", help: "Switch the model, or say which it is" },
    effort: { args: "[value]", help: "Switch the reasoning effort, or say which it is" },
    mode: { args: "[value]", help: "Switch the permission mode, or say which it is" },
    config: { args: "<key> [value]", help: "Any option the agent offers" },
    // The conversation's own, from any tab of the session.
    respond: "Into the open request",
    attach: "Choose images to attach",
    attachments: "Remove what is attached",
    "<number>": "Go to that turn",
  },
});

/** The conversation's commands, run there from another tab. */
const CONVERSATION_ONLY = ["respond", "attach", "attachments", "<number>"] as const;

export interface SessionKeysOptions {
  readonly session: Session;
  readonly view: SessionView;
  readonly call: Call;
  /** The tabs, the conversation first, and the one shown. */
  readonly tabs: readonly string[];
  readonly selected: string;
  /** The conversation tab's id. */
  readonly conversation: string;
}

/** Binds the session's keys; returns what it draws (the full-access confirmation). */
export function useSessionKeys(o: SessionKeysOptions): ReactNode {
  const enabled = useKeysEnabled();
  const keys = useKeyEngine();
  const { session, view, call } = o;
  const [confirm, setConfirm] = useState<{ target: ConfigTarget; value: ConfigValue } | null>(null);

  const goToTab = (id: string) => {
    navigate(id === o.conversation ? pathOf("s", session.id) : pathOf("s", session.id, id), {
      replace: true,
    });
  };

  const stop = (say: CommandContext["say"]): Promise<void> | undefined => {
    if (view.runningTurn === null) {
      say("No turn is running");
      return undefined;
    }
    return call("turn/interrupt", { session_id: session.id }).then(() => say("Stopping the turn"));
  };

  const targets = () =>
    configTargets(view.capabilities ?? session.capabilities, view.config ?? session.config);

  const apply = async (target: ConfigTarget, value: ConfigValue, say: CommandContext["say"]) => {
    const result = await call("session/set_config", {
      session_id: session.id,
      key: target.key,
      value,
    });
    say(`${target.label}: ${effectText(result.effect)}`);
  };

  /** `:model`, `:effort`, `:mode` and `:config`: say the value, or set it. */
  const setOrSay = (key: string, text: string | undefined, ctx: CommandContext) => {
    const target = targets().find((t) => t.key === key);
    if (target === undefined) {
      ctx.say(`This agent offers no ${key === MODE_KEY ? "permission modes" : key}`, {
        error: true,
      });
      return undefined;
    }
    if (text === undefined || text === "") {
      ctx.say(describeValue(target));
      return undefined;
    }
    const value = parseValue(target, text);
    if (value === null) {
      ctx.say(`Not a value of ${target.label}: ${text}`, { error: true });
      return undefined;
    }
    if (asksFirst(target.key, value)) {
      setConfirm({ target, value });
      return undefined;
    }
    return apply(target, value, ctx.say);
  };
  const complete = (key: string) => (argv: readonly string[]) => {
    const target = targets().find((t) => t.key === key);
    return argv.length === 1 && target !== undefined ? valueChoices(target) : [];
  };

  // A conversation command typed on another tab: to the conversation, then run there.
  const pending = useRef<string | null>(null);
  const elsewhere = (line: string) => () => {
    if (o.selected === o.conversation) return false;
    pending.current = line;
    goToTab(o.conversation);
    return true;
  };
  useEffect(() => {
    const line = pending.current;
    if (o.selected !== o.conversation || line === null) return;
    pending.current = null;
    keys.run(line);
  }, [o.selected, o.conversation, keys]);

  const fallbacks: Record<(typeof CONVERSATION_ONLY)[number], (ctx: CommandContext) => unknown> = {
    respond: () => elsewhere("respond")(),
    attach: () => elsewhere("attach")(),
    attachments: () => elsewhere("attachments")(),
    "<number>": ({ args }) => elsewhere(args)(),
  };

  useKeys(
    SESSION_KEYS,
    {
      keys: {
        gt: ({ count }) => {
          const at = o.tabs.indexOf(o.selected);
          const next = count !== null ? count - 1 : (at + 1) % o.tabs.length;
          const id = o.tabs[next];
          if (id !== undefined) goToTab(id);
        },
        gT: ({ count }) => {
          const n = o.tabs.length;
          const at = o.tabs.indexOf(o.selected);
          const id = o.tabs[(((at - (count ?? 1)) % n) + n) % n];
          if (id !== undefined) goToTab(id);
        },
        "<C-c>": ({ say }) => {
          // With text selected, Ctrl-c copies it, as always.
          if ((window.getSelection()?.toString() ?? "") !== "") return false;
          void stop(say)?.catch((err: unknown) =>
            say(err instanceof Error ? err.message : String(err), { error: true }),
          );
          return true;
        },
      },
      commands: {
        stop: ({ say }) => stop(say),
        model: { run: (ctx) => setOrSay("model", ctx.argv[0], ctx), complete: complete("model") },
        effort: {
          run: (ctx) => setOrSay("effort", ctx.argv[0], ctx),
          complete: complete("effort"),
        },
        mode: { run: (ctx) => setOrSay(MODE_KEY, ctx.argv[0], ctx), complete: complete(MODE_KEY) },
        config: {
          run: (ctx) => {
            const key = ctx.argv[0];
            if (key === undefined) {
              ctx.say("Which option?", { error: true });
              return;
            }
            return setOrSay(key, ctx.argv.slice(1).join(" "), ctx);
          },
          complete: (argv) => {
            if (argv.length === 1) return targets().map((t) => t.key);
            const target = targets().find((t) => t.key === argv[0]);
            return argv.length === 2 && target !== undefined ? valueChoices(target) : [];
          },
        },
        ...fallbacks,
      },
    },
    { enabled },
  );

  return (
    <ConfirmDialog
      open={confirm !== null}
      title="Give the agent full access?"
      description="In full access the agent edits files and runs commands without asking."
      confirmLabel="Allow full access"
      onCancel={() => setConfirm(null)}
      onConfirm={() => {
        const c = confirm;
        setConfirm(null);
        if (c !== null) {
          apply(c.target, c.value, keys.say).catch((err: unknown) =>
            keys.say(err instanceof Error ? err.message : String(err), { error: true }),
          );
        }
      }}
    >
      <p className="text-sm">
        Nothing will stop for your approval until you choose another mode. Use it only in a
        workspace you can afford to lose, such as a worktree.
      </p>
    </ConfirmDialog>
  );
}
