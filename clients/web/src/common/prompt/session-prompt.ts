// The editor and timeline share one outgoing prompt per session. Keep it separate
// from the server's history and from the next draft, even across a tab switch.
import { type AgentClient, type SessionView, ValueStore } from "@agentcode/client";
import { isKnownItem, type SessionId, type TurnId } from "@agentcode/protocol";
import { type Draft, EMPTY_DRAFT } from "./draft";

export interface Outgoing {
  readonly draft: Draft;
  readonly previousIndex: number;
  readonly steering: TurnId | null;
  readonly previousMessages: ReadonlySet<string>;
  readonly accepted: TurnId | null;
}

class SessionPrompt {
  readonly draft = new ValueStore(EMPTY_DRAFT);
  readonly outgoing = new ValueStore<Outgoing | null>(null);
  readonly error = new ValueStore<string | null>(null);

  update = (next: Draft | ((draft: Draft) => Draft)) => {
    this.draft.set(typeof next === "function" ? next(this.draft.getSnapshot()) : next);
  };

  begin(draft: Draft, view: SessionView): Outgoing {
    const steering = view.runningTurn?.id ?? null;
    const items = steering ? view.turns.find((t) => t.turn.id === steering)?.items : [];
    const pending = {
      draft,
      previousIndex: view.turns.at(-1)?.turn.index ?? -1,
      steering,
      previousMessages: new Set(items?.filter((i) => i.kind === "user_message").map((i) => i.id)),
      accepted: null,
    };
    this.outgoing.set(pending);
    this.update(EMPTY_DRAFT);
    return pending;
  }

  restore(sent: Draft) {
    this.update((next) => ({
      text: [sent.text, next.text].filter(Boolean).join("\n"),
      images: [...sent.images, ...next.images],
      mentions: [...new Set([...sent.mentions, ...next.mentions])],
    }));
    this.outgoing.set(null);
  }
}

const prompts = new WeakMap<AgentClient, Map<SessionId, SessionPrompt>>();

export function sessionPrompt(client: AgentClient, id: SessionId): SessionPrompt {
  let sessions = prompts.get(client);
  if (!sessions) {
    sessions = new Map();
    prompts.set(client, sessions);
  }
  let prompt = sessions.get(id);
  if (!prompt) {
    prompt = new SessionPrompt();
    sessions.set(id, prompt);
  }
  return prompt;
}

// The event can precede the call's reply. Until we know the turn id, look only
// for a new message with the submitted text. Repeated steers can be identical.
export function hasEcho(view: SessionView, pending: Outgoing): boolean {
  const id = pending.accepted ?? pending.steering;
  const turn = id ? view.turns.find((t) => t.turn.id === id) : view.turns.at(-1);
  if (!turn || (!id && turn.turn.index <= pending.previousIndex)) return false;
  if (pending.accepted && turn.turn.status !== "running") return true;
  return turn.items.some((item) => {
    if (!isKnownItem(item) || item.kind !== "user_message" || pending.previousMessages.has(item.id))
      return false;
    const text = item.content.find((block) => block.type === "text")?.text ?? "";
    return text === pending.draft.text.trim();
  });
}
