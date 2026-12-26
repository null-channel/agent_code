import {
  type AgentClient,
  isClientError,
  isRpcError,
  newIdempotencyKey,
  ValueStore,
} from "@agentcode/client";
import type { SessionId, TurnId } from "@agentcode/protocol";
import { type FormEvent, useId, useSyncExternalStore } from "react";
import { Icon } from "../../common/icons/icons";
import { describeError } from "../../features/composer/errors";
import { onCurrentConnection } from "./connection";

interface Attempt {
  readonly text: string;
  readonly target: TurnId | null;
  readonly key: string;
}

interface Draft {
  readonly text: string;
  readonly attempt: Attempt | null;
  readonly sending: boolean;
  readonly accepted: { readonly id: TurnId; readonly previous: TurnId | null } | null;
  readonly error: string | null;
}

const EMPTY_DRAFT: Draft = { text: "", attempt: null, sending: false, accepted: null, error: null };
// Drafts remain with their connection and session when the user opens another chat.
const drafts = new WeakMap<AgentClient, Map<SessionId, ValueStore<Draft>>>();

function draftFor(client: AgentClient, id: SessionId): ValueStore<Draft> {
  let sessions = drafts.get(client);
  if (sessions === undefined) {
    sessions = new Map();
    drafts.set(client, sessions);
  }
  let store = sessions.get(id);
  if (store === undefined) {
    store = new ValueStore(EMPTY_DRAFT);
    sessions.set(id, store);
  }
  return store;
}

interface ComposerProps {
  readonly client: AgentClient;
  readonly sessionId: SessionId;
  readonly canEdit: boolean;
  readonly canSend: boolean;
  readonly steerTarget: TurnId | null;
  readonly newestTurn: TurnId | null;
  readonly follow: () => void;
  readonly status: string | null;
}

export function Composer({
  client,
  sessionId,
  canEdit,
  canSend,
  steerTarget,
  newestTurn,
  follow,
  status,
}: ComposerProps) {
  const store = draftFor(client, sessionId);
  const draft = useSyncExternalStore(store.subscribe, store.getSnapshot);
  const statusId = useId();
  const waiting =
    draft.accepted !== null &&
    newestTurn === draft.accepted.previous &&
    newestTurn !== draft.accepted.id;
  const targetChanged = draft.attempt !== null && draft.attempt.target !== steerTarget;
  const action =
    draft.attempt !== null ? "Retry send" : steerTarget === null ? "Send" : "Send to running turn";

  const send = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const current = store.getSnapshot();
    if (!canSend || waiting || targetChanged || current.sending || current.text.trim() === "")
      return;
    const retry = current.attempt;
    const attempt =
      retry?.text === current.text && retry.target === steerTarget
        ? retry
        : { text: current.text, target: steerTarget, key: newIdempotencyKey() };
    store.set({ ...current, attempt, sending: true, accepted: null, error: null });
    follow();
    const method = steerTarget === null ? "turn/start" : "turn/steer";
    try {
      const result = await onCurrentConnection(client, (options) =>
        client.call(
          method,
          { session_id: sessionId, input: [{ type: "text", text: attempt.text }] },
          { ...options, idempotencyKey: attempt.key },
        ),
      );
      store.set({
        ...EMPTY_DRAFT,
        accepted: method === "turn/start" ? { id: result.turn_id, previous: newestTurn } : null,
      });
    } catch (error) {
      // Keep the same key when the reply may have been lost. A definite server refusal ends it.
      const rejected = isRpcError(error) || isClientError(error, "too_large");
      store.set({
        ...current,
        attempt: rejected ? null : attempt,
        error: rejected
          ? describeError(error)
          : "Delivery could not be confirmed. Check the conversation before sending again.",
      });
    }
  };

  return (
    <form className="mchat-composer" aria-label="Message composer" onSubmit={send}>
      {draft.error !== null ? (
        <p className="mchat-composer-note mchat-error" role="alert">
          {draft.error}
        </p>
      ) : null}
      {targetChanged && !draft.sending ? (
        <button
          type="button"
          className="mchat-button mchat-button-quiet"
          onClick={() => store.set({ ...draft, attempt: null, error: null })}
        >
          Keep as a new draft
        </button>
      ) : null}
      <div className="mchat-composer-field">
        <textarea
          aria-label="Message"
          aria-describedby={statusId}
          placeholder={canEdit ? "Write a follow-up…" : "Read-only conversation"}
          rows={2}
          value={draft.text}
          readOnly={!canEdit || draft.sending}
          onChange={(event) =>
            store.set({ ...draft, text: event.target.value, attempt: null, error: null })
          }
        />
        <button
          type="submit"
          className="mchat-button mchat-button-primary mchat-send"
          disabled={
            !canSend || waiting || targetChanged || draft.sending || draft.text.trim() === ""
          }
          aria-label={action}
        >
          <Icon name="send" size={19} />
        </button>
      </div>
      <p className="mchat-composer-note" id={statusId} role="status">
        {draft.sending ? "Sending…" : waiting ? "Starting turn…" : status}
      </p>
    </form>
  );
}
