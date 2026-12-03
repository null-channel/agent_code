// PLACEHOLDER request cards, to be replaced by work package A7: a bare card per open
// request. A permission request shows its options as buttons; a question request shows
// each question's options and a text box (masked when secret). Either can be declined.

import type { Answer, Question, Request, Resolution } from "@agentcode/protocol";
import { isKnownRequest } from "@agentcode/protocol";
import { type FormEvent, useState } from "react";
import { Button } from "../../common/components/Button";
import { inputClass } from "../../common/components/Field";
import { hasScope } from "../../common/hooks/capabilities";
import type { SessionFeatureProps } from "../../extensions/types";

export function RequestCards({ view, session, call, scopes }: SessionFeatureProps) {
  if (view.openRequests.length === 0) return null;
  const canAnswer = hasScope(scopes, "operate");
  const respond = (request: Request, resolution: Resolution) =>
    call("request/respond", { session_id: session.id, request_id: request.id, resolution });
  return (
    <section className="mx-auto flex max-w-3xl flex-col gap-2 px-4 py-2" aria-label="Open requests">
      {view.openRequests.map((r) => (
        <RequestCard key={r.id} request={r} respond={respond} canAnswer={canAnswer} />
      ))}
    </section>
  );
}

function RequestCard({
  request,
  respond,
  canAnswer,
}: {
  request: Request;
  respond: (r: Request, resolution: Resolution) => Promise<unknown>;
  canAnswer: boolean;
}) {
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const send = async (resolution: Resolution) => {
    setBusy(true);
    setError(null);
    try {
      await respond(request, resolution);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  let body: React.ReactNode;
  if (!isKnownRequest(request)) {
    body = <p className="text-sm text-muted">A request this version cannot show.</p>;
  } else if (request.kind === "permission") {
    body = (
      <>
        <p className="text-sm font-medium">{request.permission.title}</p>
        <div className="flex flex-wrap gap-2">
          {request.permission.options.map((o) => (
            <Button
              key={o.id}
              size="sm"
              variant={o.kind.startsWith("deny") ? "secondary" : "primary"}
              disabled={busy || !canAnswer}
              onClick={() => void send({ type: "option", option_id: o.id })}
            >
              {o.label}
            </Button>
          ))}
        </div>
      </>
    );
  } else {
    body = (
      <QuestionForm
        questions={request.question.questions}
        disabled={busy || !canAnswer}
        onSubmit={(answers) => void send({ type: "answers", answers })}
      />
    );
  }

  return (
    <section
      className="flex flex-col gap-2 rounded-lg border border-warn/50 bg-surface p-3 shadow-sm"
      aria-label={request.kind === "question" ? "Question" : "Permission request"}
      data-request-id={request.id}
    >
      {body}
      <div className="flex items-center gap-2">
        {error !== null ? (
          <p role="alert" className="text-xs text-danger">
            {error}
          </p>
        ) : null}
        <Button
          size="sm"
          variant="ghost"
          className="ml-auto"
          disabled={busy || !canAnswer}
          onClick={() => void send({ type: "declined" })}
        >
          Dismiss
        </Button>
      </div>
    </section>
  );
}

function QuestionForm({
  questions,
  disabled,
  onSubmit,
}: {
  questions: readonly Question[];
  disabled: boolean;
  onSubmit: (answers: Record<string, Answer>) => void;
}) {
  const [chosen, setChosen] = useState<Record<string, string[]>>({});
  const [texts, setTexts] = useState<Record<string, string>>({});
  const submit = (e: FormEvent) => {
    e.preventDefault();
    const answers: Record<string, Answer> = {};
    for (const q of questions) {
      const option_ids = chosen[q.id] ?? [];
      const text = texts[q.id]?.trim() ?? "";
      if (option_ids.length === 0 && text === "") continue;
      answers[q.id] = text === "" ? { option_ids } : { option_ids, text };
    }
    onSubmit(answers);
  };
  const toggle = (q: Question, id: string, on: boolean) =>
    setChosen((prev) => {
      const held = prev[q.id] ?? [];
      const next = q.multi ? (on ? [...held, id] : held.filter((x) => x !== id)) : on ? [id] : [];
      return { ...prev, [q.id]: next };
    });
  return (
    <form className="flex flex-col gap-3" onSubmit={submit}>
      {questions.map((q) => {
        const options = q.options ?? [];
        const freeText = options.length === 0 || q.allow_other;
        return (
          <fieldset key={q.id} className="flex flex-col gap-1">
            <legend className="text-sm font-medium">
              {q.header !== undefined ? `${q.header}: ` : ""}
              {q.text}
            </legend>
            {options.map((o) => (
              <label key={o.id} className="inline-flex items-center gap-2 text-sm">
                <input
                  type={q.multi ? "checkbox" : "radio"}
                  name={`q-${q.id}`}
                  checked={(chosen[q.id] ?? []).includes(o.id)}
                  onChange={(e) => toggle(q, o.id, e.target.checked)}
                  disabled={disabled}
                />
                {o.label}
                {o.description !== undefined ? (
                  <span className="text-xs text-muted">{o.description}</span>
                ) : null}
              </label>
            ))}
            {freeText ? (
              <input
                type={q.secret ? "password" : "text"}
                aria-label={options.length === 0 ? q.text : `${q.text} (other)`}
                placeholder={options.length === 0 ? "Your answer" : "Other"}
                autoComplete="off"
                className={inputClass}
                value={texts[q.id] ?? ""}
                onChange={(e) => setTexts((prev) => ({ ...prev, [q.id]: e.target.value }))}
                disabled={disabled}
              />
            ) : null}
          </fieldset>
        );
      })}
      <div>
        <Button type="submit" size="sm" variant="primary" disabled={disabled}>
          Answer
        </Button>
      </div>
    </form>
  );
}
