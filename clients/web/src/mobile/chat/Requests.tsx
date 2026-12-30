import type { AnyItem, PermissionOption, Request, Resolution } from "@agentcode/protocol";
import { isKnownItem, isKnownRequest } from "@agentcode/protocol";
import { useId, useRef, useState } from "react";
import { Icon } from "../../common/icons/icons";
import {
  AccessDuration,
  temporary,
  useAccessDuration,
} from "../../features/composer/AccessDuration";
import { describeError } from "../../features/composer/errors";
import { QuestionForm } from "../../features/composer/QuestionForm";

export interface RequestCardProps {
  readonly request: Request;
  readonly item?: AnyItem | undefined;
  readonly blocked: string | null;
  readonly respond: (request: Request, resolution: Resolution) => Promise<void>;
}

function optionScope(kind: PermissionOption["kind"]): string | null {
  switch (kind) {
    case "allow_once":
    case "deny":
      return null;
    case "allow_session":
      return "Applies for the rest of this session.";
    case "allow_always":
      return "Saves an allow rule for future requests.";
    case "deny_always":
      return "Saves a deny rule for future requests.";
    default:
      return "The agent provided this option.";
  }
}

export function RequestCard({ request, item, blocked, respond }: RequestCardProps) {
  const duration = useAccessDuration();
  const titleId = useId();
  const inFlight = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<PermissionOption | null>(null);
  const disabled = blocked !== null || busy;
  const permit =
    isKnownRequest(request) && request.kind === "permission" ? request.permission : null;
  const question = isKnownRequest(request) && request.kind === "question" ? request.question : null;
  const send = async (resolution: Resolution) => {
    if (disabled || inFlight.current) return;
    inFlight.current = true;
    setBusy(true);
    setError(null);
    try {
      await respond(request, resolution);
    } catch (cause) {
      // Avoid echoing any part of a secret answer if a driver includes it in an error.
      setError(
        question?.questions.some((entry) => entry.secret)
          ? "Could not confirm your answer. Check whether the request is still open."
          : describeError(cause),
      );
      inFlight.current = false;
      setBusy(false);
    }
  };
  const choose = (option: PermissionOption) => {
    if (optionScope(option.kind) !== null) setConfirm(option);
    else void send({ type: "option", option_id: option.id });
  };

  return (
    <section className="mchat-request" aria-labelledby={titleId}>
      <h2 id={titleId} className="mchat-request-heading">
        <Icon name={permit === null ? "chat" : "shield"} size={17} />
        {permit !== null
          ? "Approval requested"
          : question !== null
            ? "Agent question"
            : "Agent request"}
      </h2>
      {permit !== null ? (
        <>
          <p className="mchat-request-title">{permit.title}</p>
          {permit.description ? <p className="mchat-plain">{permit.description}</p> : null}
          {item && isKnownItem(item) && item.kind === "tool_call" ? (
            <ToolInput item={item} />
          ) : null}
          {confirm === null ? (
            <div className="mchat-request-actions">
              {permit.options.map((option) => (
                <button
                  key={option.id}
                  type="button"
                  className={`mchat-button${option.kind === "allow_once" ? " mchat-button-primary" : ""}`}
                  disabled={disabled}
                  onClick={() => choose(option)}
                >
                  {option.label}
                </button>
              ))}
            </div>
          ) : (
            <div className="mchat-confirm">
              <p>
                <strong>{confirm.label}</strong>
                {temporary(confirm) ? null : ` · ${optionScope(confirm.kind)}`}
              </p>
              {temporary(confirm) ? (
                <AccessDuration duration={duration} disabled={disabled} />
              ) : null}
              <div className="mchat-request-actions">
                <button
                  type="button"
                  className="mchat-button"
                  disabled={busy}
                  onClick={() => setConfirm(null)}
                >
                  Cancel
                </button>
                <button
                  type="button"
                  className="mchat-button mchat-button-primary"
                  disabled={disabled || (temporary(confirm) && !duration.valid)}
                  onClick={() => void send(duration.resolution(confirm))}
                >
                  Confirm
                </button>
              </div>
            </div>
          )}
        </>
      ) : question !== null ? (
        <div className="mchat-question">
          <QuestionForm
            questions={question.questions}
            disabled={disabled}
            requireAnswer
            onSubmit={(answers) => void send({ type: "answers", answers })}
          />
        </div>
      ) : (
        <p className="mchat-plain">This request type needs a newer client.</p>
      )}
      {(permit !== null || question !== null) && confirm === null ? (
        <div className="mchat-request-actions">
          <button
            type="button"
            className="mchat-button mchat-button-quiet"
            disabled={disabled}
            onClick={() => void send({ type: "declined" })}
          >
            {permit === null ? "Skip question" : "Decline request"}
          </button>
        </div>
      ) : null}
      {blocked !== null ? <p className="mchat-muted">{blocked}</p> : null}
      {busy ? <p role="status">Sending response…</p> : null}
      {error !== null ? (
        <p className="mchat-error" role="alert">
          {error}
        </p>
      ) : null}
    </section>
  );
}

function ToolInput({ item }: { readonly item: Extract<AnyItem, { kind: "tool_call" }> }) {
  const command = item.content.find((entry) => entry.type === "terminal");
  if (command?.type === "terminal") {
    return (
      <pre>
        {command.cwd ? `${command.cwd}\n` : ""}
        {command.command}
      </pre>
    );
  }
  if (item.input === undefined) return null;
  return (
    <details className="mchat-details">
      <summary>Tool input</summary>
      <pre>{typeof item.input === "string" ? item.input : JSON.stringify(item.input, null, 2)}</pre>
    </details>
  );
}
