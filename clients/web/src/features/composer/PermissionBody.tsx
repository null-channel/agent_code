// The body of a permission card: what is asked (the title and the description as plain text,
// hidden characters marked), the tool call it is about in full (see ToolCallDetail), one
// button per option the request offers (styled by the option's kind; an unknown kind is
// neutral) and a note for the agent, sent with a denial.

import type { AnyItem, PermissionOption, PermissionPrompt } from "@agentcode/protocol";
import { useId, useRef, useState } from "react";
import {
  Button,
  type ButtonProps,
  inputClass,
  Revealed,
  Tooltip,
  useOverflows,
} from "../../common";
import { own } from "../../common/lookup";
import { AccessDuration, temporary, type useAccessDuration } from "./AccessDuration";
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
  return own(KIND_STYLES, kind) ?? NEUTRAL;
}

/** What each option kind does, in a few plain words. */
const KIND_DOES: Readonly<Record<string, string>> = {
  allow_once: "allows this once",
  allow_session: "allows for this session",
  allow_always: "allows from now on",
  deny: "denies this once",
  deny_always: "denies from now on",
};

const ALLOW_WORDS = /\b(allow|allowed|accept|approve|yes|run|proceed|continue|ok|okay|trust)\b/i;
const DENY_WORDS =
  /\b(deny|denied|reject|refuse|decline|no|not|never|block|cancel|stop|don'?t|skip|abort)\b/i;
const ALWAYS_WORDS = /\b(always|from now on|forever|permanent(ly)?|rule|don'?t ask|never ask)\b/i;
const SESSION_WORDS = /\bsession\b/i;

/**
 * What an option does, said plainly, when its label does not say so itself; null when it
 * does. The label is the agent's text and the kind is what the server acts on: a label
 * "Deny" on an `allow_always` option, or "Allow once" on one that saves a rule, must not be
 * all the person sees. Labels in other words than these (another language, an agent's own
 * wording) get the plain words too, which costs nothing.
 */
export function optionDoes(option: PermissionOption): string | null {
  const does = own(KIND_DOES, option.kind);
  if (does === undefined) return `kind: ${option.kind}`;
  const label = option.label;
  const allows = option.kind.startsWith("allow");
  const sayYes = ALLOW_WORDS.test(label);
  const sayNo = DENY_WORDS.test(label);
  const direction = allows ? sayYes && !sayNo : sayNo && !sayYes;
  const always = ALWAYS_WORDS.test(label);
  const session = SESSION_WORDS.test(label);
  let scope: boolean;
  if (option.kind.endsWith("_always")) scope = always;
  else if (option.kind === "allow_session") scope = session && !always;
  else scope = !always && !session;
  return direction && scope ? null : does;
}

/** True for the option kinds that refuse. */
export function isDenial(kind: string): boolean {
  return kind === "deny" || kind === "deny_always";
}

export function PermissionBody({
  duration,
  prompt,
  item,
  linked = true,
  disabled,
  note,
  onNote,
  onChoose,
}: {
  readonly duration: ReturnType<typeof useAccessDuration>;
  readonly prompt: PermissionPrompt;
  readonly item: AnyItem | undefined;
  /** Whether the request names an item (`item_id`); `item` is that item when held. */
  readonly linked?: boolean;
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
      <ToolCallDetail item={item} linked={linked} promptTitle={prompt.title} />
      {options.some(temporary) ? <AccessDuration duration={duration} disabled={disabled} /> : null}
      <fieldset className="flex flex-wrap gap-2">
        <legend className="sr-only">Options</legend>
        {options.map((o) => {
          const style = temporary(o) ? NEUTRAL : optionStyle(o.kind);
          const button = (
            <Button
              key={o.id}
              size="sm"
              variant={style.variant}
              className={style.className}
              data-option-kind={o.kind}
              disabled={disabled || (temporary(o) && !duration.valid)}
              onClick={() => onChoose(o)}
            >
              <Revealed text={o.label} exact />
              {temporary(o) && o.label === "Grant temporarily" ? null : <OptionDoes option={o} />}
            </Button>
          );
          // What the option means, on hover and on keyboard focus alike.
          return style.hint !== undefined ? (
            <Tooltip key={o.id} text={style.hint}>
              {button}
            </Tooltip>
          ) : (
            button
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
            <Button
              size="sm"
              variant="ghost"
              disabled={disabled}
              data-add-note=""
              onClick={() => setShowNote(true)}
            >
              Add a note for the agent
            </Button>
          </div>
        )
      ) : null}
    </>
  );
}

/** The plain words for what an option does, when its label does not say it (see `optionDoes`). */
function OptionDoes({ option }: { readonly option: PermissionOption }) {
  const does = optionDoes(option);
  if (does === null) return null;
  return (
    <span className="text-xs font-normal" data-option-does="">
      {` (${does})`}
    </span>
  );
}
