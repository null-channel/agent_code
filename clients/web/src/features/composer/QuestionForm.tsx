// The questions of a question request: single choice (radios), multiple choice (checkboxes)
// or free text, with an "other" text box where the question allows it. Secret answers are
// masked and never shown again. Answers typed here stay when sending fails.

import type { Answer, Question } from "@agentcode/protocol";
import { type FormEvent, useId, useState } from "react";
import { Button, inputClass, Revealed } from "../../common";
import { own } from "../../common/lookup";

/** The answers for `questions` from the choices and texts held; unanswered ones are left out. */
export function buildAnswers(
  questions: readonly Question[],
  chosen: Readonly<Record<string, readonly string[]>>,
  texts: Readonly<Record<string, string>>,
): Record<string, Answer> {
  // Entries, not assignment: assigning to a key spelled `__proto__` would set the object's
  // prototype and the answer to a question with that id would be lost.
  const answers: [string, Answer][] = [];
  for (const q of questions) {
    const known = new Set((q.options ?? []).map((o) => o.id));
    const option_ids = (own(chosen, q.id) ?? []).filter((id) => known.has(id));
    const freeText = (q.options ?? []).length === 0 || q.allow_other;
    const raw = freeText ? (own(texts, q.id) ?? "") : "";
    const text = q.secret ? raw : raw.trim();
    if (option_ids.length === 0 && text === "") continue;
    answers.push([q.id, text === "" ? { option_ids } : { option_ids, text }]);
  }
  return Object.fromEntries(answers);
}

export function QuestionForm({
  questions,
  disabled,
  requireAnswer = false,
  onSubmit,
}: {
  readonly questions: readonly Question[];
  readonly disabled: boolean;
  readonly requireAnswer?: boolean;
  readonly onSubmit: (answers: Record<string, Answer>) => void;
}) {
  const [chosen, setChosen] = useState<Record<string, string[]>>({});
  const [texts, setTexts] = useState<Record<string, string>>({});

  const answers = buildAnswers(questions, chosen, texts);
  const canSend = !disabled && (!requireAnswer || Object.keys(answers).length > 0);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (canSend) onSubmit(answers);
  };
  const choose = (q: Question, id: string, on: boolean) => {
    setChosen((prev) => {
      const held = own(prev, q.id) ?? [];
      const next = q.multi ? (on ? [...held, id] : held.filter((x) => x !== id)) : on ? [id] : [];
      return { ...prev, [q.id]: next };
    });
    // A single choice is either an option or the other text, not both.
    if (!q.multi && on) setTexts(({ [q.id]: _, ...rest }) => rest);
  };
  const type = (q: Question, value: string) => {
    setTexts((prev) => ({ ...prev, [q.id]: value }));
    if (!q.multi && (q.options ?? []).length > 0 && value !== "") {
      setChosen(({ [q.id]: _, ...rest }) => rest);
    }
  };

  return (
    <form className="flex flex-col gap-3" onSubmit={submit}>
      {questions.map((q) => (
        <QuestionField
          key={q.id}
          question={q}
          chosen={own(chosen, q.id) ?? []}
          text={own(texts, q.id) ?? ""}
          disabled={disabled}
          onChoose={(id, on) => choose(q, id, on)}
          onType={(value) => type(q, value)}
        />
      ))}
      <div>
        <Button type="submit" size="sm" variant="primary" disabled={!canSend}>
          Answer
        </Button>
      </div>
    </form>
  );
}

function QuestionField({
  question: q,
  chosen,
  text,
  disabled,
  onChoose,
  onType,
}: {
  readonly question: Question;
  readonly chosen: readonly string[];
  readonly text: string;
  readonly disabled: boolean;
  readonly onChoose: (id: string, on: boolean) => void;
  readonly onType: (value: string) => void;
}) {
  const name = useId();
  const options = q.options ?? [];
  const freeText = options.length === 0 || q.allow_other;
  return (
    <fieldset className="flex flex-col gap-1" data-question={q.multi ? "multi" : "single"}>
      <legend className="mb-1 text-sm font-medium break-words whitespace-pre-wrap">
        {q.header !== undefined && q.header !== "" ? (
          <span className="mr-1 rounded bg-raised px-1.5 py-0.5 text-xs text-muted">
            <Revealed text={q.header} />
          </span>
        ) : null}
        <Revealed text={q.text} />
      </legend>
      {q.multi && options.length > 0 ? (
        <p className="text-xs text-muted">Choose any that apply.</p>
      ) : null}
      {options.map((o) => (
        <label key={o.id} className="inline-flex items-baseline gap-2 text-sm">
          <input
            type={q.multi ? "checkbox" : "radio"}
            name={name}
            value={o.id}
            checked={chosen.includes(o.id)}
            onChange={(e) => onChoose(o.id, e.target.checked)}
            disabled={disabled}
          />
          <span>
            <Revealed text={o.label} />
          </span>
          {o.description !== undefined && o.description !== "" ? (
            <span className="text-xs text-muted">
              <Revealed text={o.description} />
            </span>
          ) : null}
        </label>
      ))}
      {freeText ? (
        <input
          type={q.secret ? "password" : "text"}
          aria-label={options.length === 0 ? q.text : `${q.text} (other)`}
          placeholder={options.length === 0 ? "Your answer" : "Other"}
          autoComplete="off"
          spellCheck={q.secret ? false : undefined}
          className={inputClass}
          value={text}
          onChange={(e) => onType(e.target.value)}
          disabled={disabled}
        />
      ) : null}
    </fieldset>
  );
}
