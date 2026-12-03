// The body of a permission card: what is asked, the tool call it is about, one button per
// option the request offers (styled by the option's kind; an unknown kind is neutral) and a
// note for the agent, sent with a denial.

import type { AnyItem, PermissionOption, PermissionPrompt } from "@agentcode/protocol";
import { isKnownItem } from "@agentcode/protocol";
import { useId, useState } from "react";
import {
  Button,
  type ButtonProps,
  CodeBlock,
  cx,
  inputClass,
  Markdown,
  ToolKindIcon,
  toolKindLabel,
} from "../../common";

/** Most characters of a tool's input shown in a card. */
const INPUT_PREVIEW = 2000;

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
  return (
    <>
      <p className="text-sm font-medium">{prompt.title}</p>
      {prompt.description !== undefined && prompt.description !== "" ? (
        <Markdown text={prompt.description} className="text-sm text-muted" />
      ) : null}
      <ToolCallSummary item={item} promptTitle={prompt.title} />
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
              {o.label}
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

/** The tool call a request is about: its kind, its title and a preview of its input. */
function ToolCallSummary({
  item,
  promptTitle,
}: {
  readonly item: AnyItem | undefined;
  readonly promptTitle: string;
}) {
  if (item === undefined || !isKnownItem(item) || item.kind !== "tool_call") return null;
  const tool = item.tool;
  const command = item.content.find((c) => c.type === "terminal");
  let preview: string | null = null;
  if (command !== undefined && "command" in command && typeof command.command === "string") {
    preview = command.command;
  } else if (item.input !== undefined && item.input !== null) {
    const text = JSON.stringify(item.input, null, 2) ?? "";
    preview = text.length > INPUT_PREVIEW ? `${text.slice(0, INPUT_PREVIEW)}…` : text;
  }
  // The prompt's title often repeats the call's title; say it once.
  const title = tool.title !== undefined && tool.title !== promptTitle ? tool.title : tool.name;
  return (
    <div className="flex flex-col gap-1 rounded-md border border-line bg-raised/50 p-2">
      <p className="flex items-center gap-1.5 text-xs text-muted" data-testid="request-tool">
        <ToolKindIcon kind={tool.kind} size={14} />
        <span>{toolKindLabel(tool.kind)}</span>
        <span className={cx("min-w-0 truncate font-mono text-fg")}>{title}</span>
      </p>
      {preview !== null && preview !== title ? (
        <CodeBlock code={preview} className="max-h-40 overflow-auto text-xs" noCopy />
      ) : null}
    </div>
  );
}
