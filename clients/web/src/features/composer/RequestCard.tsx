// One request card: a permission request or a question while it is open, a short line once
// another client answered it or it expired, and a neutral card for a request kind this
// version does not know. Every open card can be dismissed, which declines it. A failed
// answer is shown on the card with what the server said; what was typed stays.

import type { AnyItem, PermissionOption, Request, Resolution } from "@agentcode/protocol";
import { isKnownRequest } from "@agentcode/protocol";
import { forwardRef, type ReactNode, useEffect, useRef, useState } from "react";
import { Button, cx, IconButton, Revealed, Tooltip } from "../../common";
import { Progress } from "../../common/prompt/PromptPreview";
import { isAsyncQuestion } from "../../common/requests";
import { temporary, useAccessDuration } from "./AccessDuration";
import { enterCard, useCardKeys } from "./card-keys";
import { describeError } from "./errors";
import { PermissionBody } from "./PermissionBody";
import { QuestionForm } from "./QuestionForm";
import type { CardActions } from "./request-keys";

/** The card's accessible name while the request is open. */
export function requestLabel(request: Request): string {
  if (!isKnownRequest(request)) return "Request";
  return request.kind === "question" ? "Question" : "Permission request";
}

/** One line saying how a request that is no longer open ended. */
export function outcomeText(request: Request): string {
  if (request.status === "expired") {
    if (isAsyncQuestion(request)) return "This question closed. You can still reply in the prompt.";
    return "No longer waiting: the agent withdrew this request or its turn ended.";
  }
  if (request.status !== "resolved") return "This request can no longer be answered.";
  const by = request.resolved_by?.client;
  const where = by !== undefined && by !== "" ? ` in ${by}` : " elsewhere";
  const r = request.resolution as Resolution | { type: string } | undefined;
  if (r === undefined) return `Answered${where}.`;
  switch (r.type) {
    case "option": {
      const id = (r as { option_id?: unknown }).option_id;
      const option =
        isKnownRequest(request) && request.kind === "permission"
          ? request.permission.options.find((o) => o.id === id)
          : undefined;
      return option !== undefined ? `Answered${where}: ${option.label}.` : `Answered${where}.`;
    }
    case "declined":
      return `Dismissed${where}.`;
    default:
      // Answers are not repeated: a secret one must not be shown again.
      return `Answered${where}.`;
  }
}

export interface RequestCardProps {
  readonly request: Request;
  /** The tool call the request is about, when held. */
  readonly item: AnyItem | undefined;
  readonly canAnswer: boolean;
  readonly respond: (resolution: Resolution) => Promise<void>;
  /** Closes a card that is no longer open. */
  readonly onClose: () => void;
  /** Receives what the keys can ask of the card while it is open (null when it goes). */
  readonly register?: (actions: CardActions | null) => void;
  /** Leaves the card from the keys (Esc): back to where the cursor was. */
  readonly onLeave?: () => void;
}

export const RequestCard = forwardRef<HTMLElement, RequestCardProps>(function RequestCard(
  { request, item, canAnswer, respond, onClose, register, onLeave },
  ref,
) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const duration = useAccessDuration();
  const [note, setNote] = useState("");
  const open = request.status === "open";
  const disabled = busy || !canAnswer || !open;
  const card = useRef<HTMLElement | null>(null);
  const setRef = (el: HTMLElement | null) => {
    card.current = el;
    if (typeof ref === "function") ref(el);
    else if (ref !== null) ref.current = el;
  };
  const onCardKey = useCardKeys({ card, open, leave: () => onLeave?.() });

  const send = async (resolution: Resolution) => {
    setBusy(true);
    setError(null);
    try {
      await respond(resolution);
      // Stays busy: the card closes when the server reports the request resolved, and a
      // second answer in between would only be refused.
    } catch (err) {
      setError(describeError(err));
      setBusy(false);
    }
  };
  const withNote = <T extends object>(r: T): T & { note?: string } =>
    note.trim() === "" ? r : { ...r, note: note.trim() };
  const choose = (o: PermissionOption) => {
    if (temporary(o) && !duration.valid) return;
    const deny = o.kind === "deny" || o.kind === "deny_always";
    void send(
      deny ? withNote({ type: "option" as const, option_id: o.id }) : duration.resolution(o),
    );
  };
  const dismiss = () => void send(withNote({ type: "declined" as const }));

  // What the request keys ask of this card, by the option's kind (never its label).
  const actions = useRef<CardActions | null>(null);
  actions.current = {
    choose: (kind) => {
      if (disabled || !isKnownRequest(request) || request.kind !== "permission") return false;
      const option = request.permission.options.find((o) => o.kind === kind);
      if (option === undefined) return false;
      choose(option);
      return true;
    },
    dismiss: () => {
      if (!disabled) dismiss();
    },
    enter: () => enterCard(card.current),
  };
  useEffect(() => {
    if (register === undefined || !open) return;
    register({
      choose: (kind) => actions.current?.choose(kind) ?? false,
      dismiss: () => actions.current?.dismiss(),
      enter: () => actions.current?.enter(),
    });
    return () => register(null);
  }, [register, open]);

  let body: ReactNode;
  if (!isKnownRequest(request)) {
    body = (
      <p className="text-sm text-muted">
        The agent is asking something this version cannot show. You can dismiss it.
      </p>
    );
  } else if (request.kind === "permission") {
    body = (
      <PermissionBody
        duration={duration}
        prompt={request.permission}
        item={item}
        linked={request.item_id !== undefined}
        disabled={disabled}
        note={note}
        onNote={setNote}
        onChoose={choose}
      />
    );
  } else {
    body = (
      <QuestionForm
        questions={request.question.questions}
        disabled={disabled}
        requireAnswer={isAsyncQuestion(request)}
        onSubmit={(answers) => void send({ type: "answers", answers })}
      />
    );
  }

  const label = requestLabel(request);
  if (!open) {
    return (
      <section
        ref={setRef}
        tabIndex={-1}
        className="flex items-center gap-2 rounded-lg border border-line bg-surface px-3 py-2 text-sm"
        aria-label={`${label}, no longer open`}
        data-request-id={request.id}
        data-request-status={request.status}
      >
        <span className="min-w-0 flex-1">
          <span className="text-muted">
            <Revealed text={requestTitle(request)} />{" "}
          </span>
          <span role="status">{outcomeText(request)}</span>
        </span>
        <IconButton icon="close" size="sm" label="Close" onClick={onClose} />
      </section>
    );
  }
  return (
    <section
      ref={setRef}
      tabIndex={-1}
      className={cx(
        "flex flex-col gap-2 rounded-lg border border-warn/60 bg-surface p-3 shadow-sm",
        "focus:outline-2 focus:outline-accent",
      )}
      aria-label={label}
      data-request-id={request.id}
      data-request-status={request.status}
      onKeyDown={onCardKey}
    >
      <p className="text-xs font-medium uppercase tracking-wide text-warn">
        {request.kind === "question" ? "The agent asks" : "The agent needs your approval"}
      </p>
      {isAsyncQuestion(request) ? (
        <p className="text-xs text-muted">
          The agent can keep working. Reply before the turn ends.
        </p>
      ) : null}
      {body}
      <div className="flex items-center gap-2">
        {error !== null ? (
          <p role="alert" className="text-xs text-danger">
            {error}
          </p>
        ) : null}
        {busy && <Progress>Sending response…</Progress>}
        {!canAnswer ? <p className="text-xs text-muted">This connection can only read.</p> : null}
        <Tooltip text="Decline without answering" className="ml-auto inline-flex">
          <Button size="sm" variant="ghost" disabled={disabled} onClick={dismiss}>
            Dismiss
          </Button>
        </Tooltip>
      </div>
    </section>
  );
});

function requestTitle(request: Request): string {
  if (isKnownRequest(request) && request.kind === "permission") {
    return request.permission.title;
  }
  return requestLabel(request);
}
