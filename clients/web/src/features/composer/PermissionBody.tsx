// The body of a permission card: what is asked (the title and the description as plain text,
// hidden characters marked), the tool call it is about in full (see ToolCallDetail), one
// button per option the request offers (styled by the option's kind; an unknown kind is
// neutral) and a note for the agent, sent with a denial.

import type { AnyItem, PermissionOption, PermissionPrompt } from "@agentcode/protocol";
import { useId, useRef, useState } from "react";
import { Button, type ButtonProps, inputClass, Revealed, useOverflows } from "../../common";
import { ToolCallDetail } from "./ToolCallDetail";

type Style = { variant: NonNullable<ButtonProps["variant"]>; className?: string; hint?: string };

const KIND_STYLES: Readonly<Record<string, Style>> = {
  allow_once: { variant: "primary" },
  allow_session: { variant: "secondary", hint: "For the rest of this session" },
  allow_always: { variant: "secondary", hint: "From now on, saved as a rule" },
  deny: { variant: "secondary", className: "text-danger" },
  deny_always: {
    variant: "secondary",
    className: "text-danger",
    hint: "From now on, saved as a rule",
  },
};

const NEUTRAL: Style = { variant: "secondary" };

/** How an option's button looks; an option kind this version does not know is neutral. */
export function optionStyle(kind: string): Style {
  return KIND_STYLES[kind] ?? NEUTRAL;
}

/** True for the option kinds that refuse. */
export function isDenial(kind: string): boolean {
  return kind === "deny" || kind === "deny_always";
}

export function PermissionBody({
  prompt,
  item,
  disabled,
  note,
  onNote,
  onChoose,
}: {
  readonly prompt: PermissionPrompt;
  readonly item: AnyItem | undefined;
  readonly disabled: boolean;
  readonly note: string;
  readonly onNote: (note: string) => void;
  readonly onChoose: (option: PermissionOption) => void;
}) {
  const noteId = useId();
  const [showNote, setShowNote] = useState(note !== "");
  const options = Array.isArray(prompt.options) ? prompt.options : [];
  const canDeny = options.some((o) => isDenial(o.kind));
  const description = useRef<HTMLParagraphElement>(null);
  const descriptionScrolls = useOverflows(description, prompt.description);
  return (
    <>
      <p className="text-sm font-medium break-words whitespace-pre-wrap" data-request-title="">
        <Revealed text={prompt.title} exact />
      </p>
      {prompt.description !== undefined && prompt.description !== "" ? (
        // Plain text, not Markdown: what is approved is shown as it is, nothing folded away.
        <div className="flex flex-col gap-0.5">
          <p
            ref={description}
            className="max-h-60 overflow-y-auto text-sm break-words whitespace-pre-wrap text-muted"
            data-request-description=""
            // biome-ignore lint/a11y/noNoninteractiveTabindex: the box scrolls; the keyboard must reach it.
            tabIndex={0}
          >
            <Revealed text={prompt.description} exact />
          </p>
          {descriptionScrolls ? (
            <p className="text-xs font-medium text-muted" data-scroll-hint="">
              (scroll the description to see all of it)
            </p>
          ) : null}
        </div>
      ) : null}
      <ToolCallDetail item={item} promptTitle={prompt.title} />
      <fieldset className="flex flex-wrap gap-2">
        <legend className="sr-only">Options</legend>
        {options.map((o) => {
          const style = optionStyle(o.kind);
          return (
            <Button
              key={o.id}
              size="sm"
              variant={style.variant}
              className={style.className}
              title={style.hint}
              data-option-kind={o.kind}
              disabled={disabled}
              onClick={() => onChoose(o)}
            >
              <Revealed text={o.label} exact />
            </Button>
          );
        })}
        {options.length === 0 ? (
          <p className="text-xs text-muted">The agent offered no options; dismiss to deny.</p>
        ) : null}
      </fieldset>
      {canDeny || options.length === 0 ? (
        showNote ? (
          <div className="flex flex-col gap-1">
            <label htmlFor={noteId} className="text-xs text-muted">
              Note for the agent, sent if you deny or dismiss
            </label>
            <input
              id={noteId}
              className={inputClass}
              value={note}
              disabled={disabled}
              autoComplete="off"
              onChange={(e) => onNote(e.target.value)}
            />
          </div>
        ) : (
          <div>
            <Button size="sm" variant="ghost" disabled={disabled} onClick={() => setShowNote(true)}>
              Add a note for the agent
            </Button>
          </div>
        )
      ) : null}
    </>
  );
}
