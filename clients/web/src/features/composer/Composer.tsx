// The composer: a prompt box that grows with its text, images (paste, drop, file picker)
// when the agent accepts them, `@file` mentions completed through `fs/search` and sent as
// file references, `/commands` the agent advertises, a history of sent prompts and a draft
// per session. While a turn runs the send button becomes Interrupt; where the agent can be
// steered, sending adds to the running turn. Errors show here and never lose the draft. A
// prompt typed on the project's page before the session existed is sent when the composer
// first appears.

import { type ClipboardEvent, type DragEvent, useEffect, useId, useRef, useState } from "react";
import {
  hasCapability,
  hasScope,
  isTrustRefusalFor,
  needsTrust,
  TrustRefusal,
  takeFirstPrompt,
  useProject,
} from "../../common";
import type { SessionFeatureProps } from "../../extensions/types";
import { AttachmentList } from "./AttachmentList";
import { isAttachableImage, readImages } from "./attachments";
import { completionAt, draftBlocks, draftBytes, formatBytes, PROMPT_BUDGET } from "./blocks";
import { CompletionList, optionDomId } from "./CompletionList";
import { ComposerBar } from "./ComposerBar";
import { type CompletionOption, useCompletion } from "./completion";
import { type Draft, EMPTY_DRAFT, isEmptyDraft, loadDraft, saveDraft } from "./draft";
import { describeError } from "./errors";
import { loadHistory, pushHistory } from "./history";
import { keyAction } from "./prompt-keys";
import { registerPrompt } from "./request-state";

/** The tallest the prompt grows before it scrolls, in pixels. */
const MAX_HEIGHT = 320;

export function Composer(props: SessionFeatureProps) {
  // A new session is a new composer: its own draft, caret and errors.
  return <SessionComposer key={props.session.id} {...props} />;
}

interface History {
  /** Sent prompts, oldest first, as loaded when browsing began. */
  readonly list: readonly string[];
  /** The entry shown, or null when not browsing. */
  readonly index: number | null;
  /** The text typed before browsing began, restored after the newest entry. */
  readonly saved: string;
}

function SessionComposer({ view, session, capabilities, call, scopes }: SessionFeatureProps) {
  const sessionId = session.id;
  const ids = useId();
  const boxId = `prompt-${ids}`;
  const listId = `completion-${ids}`;
  const box = useRef<HTMLTextAreaElement>(null);
  const filePicker = useRef<HTMLInputElement>(null);
  const pendingCaret = useRef<number | null>(null);

  const [draft, setDraftState] = useState<Draft>(() => loadDraft(sessionId));
  const [caret, setCaret] = useState(draft.text.length);
  const [closedAt, setClosedAt] = useState<number | null>(null);
  const [active, setActive] = useState(0);
  const [history, setHistory] = useState<History>({ list: [], index: null, saved: "" });
  const [sending, setSending] = useState(false);
  const [interrupting, setInterrupting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // A turn the server refused because the session's project is not trusted (any more).
  const [trustError, setTrustError] = useState<string | null>(null);
  const project = useProject(session.project_id);
  // Once the project is trusted again, that refusal is over: a later loss of trust must not
  // bring it back.
  const projectTrusted = project?.trusted === true;
  useEffect(() => {
    if (projectTrusted) setTrustError(null);
  }, [projectTrusted]);
  const [notice, setNotice] = useState<string | null>(null);
  const [problems, setProblems] = useState<readonly string[]>([]);
  const [dragging, setDragging] = useState(false);

  const running = view.runningTurn !== null;
  const canSteer = hasCapability(capabilities, "steer");
  const canImages = hasCapability(capabilities, "images");
  const canOperate = hasScope(scopes, "operate");

  const setDraft = (next: Draft | ((d: Draft) => Draft)) => {
    setDraftState((prev) => {
      const value = typeof next === "function" ? next(prev) : next;
      saveDraft(sessionId, value);
      return value;
    });
  };

  // Completion: the token at the caret, unless the person closed it there.
  const rawToken = completionAt(draft.text, caret);
  const token =
    rawToken !== null &&
    rawToken.start !== closedAt &&
    (rawToken.kind === "mention" || capabilities.commands.length > 0)
      ? rawToken
      : null;
  const completion = useCompletion(token, capabilities.commands, call, sessionId);
  const completing = token !== null && (completion.options.length > 0 || completion.note !== null);
  const activeIndex = Math.min(active, Math.max(0, completion.options.length - 1));

  // Grow with the text; place the caret after a programmatic change.
  // biome-ignore lint/correctness/useExhaustiveDependencies: measures when the text changes.
  useEffect(() => {
    const el = box.current;
    if (el === null) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, MAX_HEIGHT)}px`;
    if (pendingCaret.current !== null) {
      el.setSelectionRange(pendingCaret.current, pendingCaret.current);
      pendingCaret.current = null;
    }
  }, [draft.text]);

  // A request card that closes with the focus in it hands the focus back here.
  useEffect(() => registerPrompt(sessionId, () => box.current?.focus()), [sessionId]);

  const setText = (text: string, nextCaret?: number) => {
    setDraft((d) => ({ ...d, text }));
    if (nextCaret !== undefined) {
      pendingCaret.current = nextCaret;
      setCaret(nextCaret);
    }
  };

  const pick = (option: CompletionOption) => {
    if (token === null) return;
    const before = draft.text.slice(0, token.start);
    const after = draft.text.slice(token.end).replace(/^ /, "");
    const insert = `${option.label} `;
    const text = before + insert + after;
    const path = option.path;
    setDraft((d) => ({
      ...d,
      text,
      mentions:
        path !== undefined && !d.mentions.includes(path) ? [...d.mentions, path] : d.mentions,
    }));
    const at = before.length + insert.length;
    pendingCaret.current = at;
    setCaret(at);
    setActive(0);
    box.current?.focus();
  };

  const attach = async (files: readonly File[]) => {
    if (files.length === 0) return;
    if (!canImages) {
      setProblems(["This agent does not accept images."]);
      return;
    }
    const { added, problems: found } = await readImages(files, draft);
    setProblems(found);
    if (added.length > 0) setDraft((d) => ({ ...d, images: [...d.images, ...added] }));
  };

  const sendDraft = async (sent: Draft) => {
    if (sending || !canOperate) return;
    if (running && !canSteer) {
      setNotice("The agent is working. Your prompt is kept; send it when the turn ends.");
      return;
    }
    if (sent.images.length > 0 && !canImages) {
      setError("This agent does not accept images. Remove them to send.");
      return;
    }
    const input = draftBlocks(sent);
    if (input.length === 0) return;
    if (draftBytes(sent) > PROMPT_BUDGET) {
      setError(
        `The prompt is larger than the ${formatBytes(PROMPT_BUDGET)} the server takes in one message. Remove an image.`,
      );
      return;
    }
    const steering = running;
    setSending(true);
    setError(null);
    setTrustError(null);
    setNotice(null);
    try {
      if (steering) await call("turn/steer", { session_id: sessionId, input });
      else await call("turn/start", { session_id: sessionId, input });
      pushHistory(sent.text);
      setHistory({ list: [], index: null, saved: "" });
      // What was sent goes; anything added while the call was out (an image pasted or
      // dropped) stays, without what was already sent.
      setDraft((d) => (d === sent ? EMPTY_DRAFT : withoutSent(d, sent)));
      setProblems([]);
      if (steering) setNotice("Added to the running turn.");
    } catch (err) {
      // Only starting a turn reopens the session on its agent; steering never asks for trust.
      if (!steering && (await isTrustRefusalFor(call, err, project, session.agent_id))) {
        setTrustError(describeError(err));
      } else setError(`${steering ? "Not added to the turn" : "Not sent"}: ${describeError(err)}`);
    } finally {
      setSending(false);
    }
  };
  const send = () => sendDraft(draft);

  // A prompt typed on the project's page before this session existed: it goes in the box and
  // is sent as the session's first turn, so a failure shows here with the text kept.
  // biome-ignore lint/correctness/useExhaustiveDependencies: once, when the composer appears.
  useEffect(() => {
    const first = takeFirstPrompt(sessionId);
    if (first === null) return;
    const queued: Draft = { ...EMPTY_DRAFT, text: first };
    setDraft(queued);
    void sendDraft(queued);
  }, []);

  const interrupt = async () => {
    setInterrupting(true);
    setError(null);
    try {
      await call("turn/interrupt", { session_id: sessionId });
    } catch (err) {
      setError(`Not interrupted: ${describeError(err)}`);
    } finally {
      setInterrupting(false);
    }
  };

  const browse = (direction: -1 | 1) => {
    const list = history.index === null ? loadHistory() : history.list;
    if (list.length === 0) return;
    const saved = history.index === null ? draft.text : history.saved;
    const current = history.index ?? list.length;
    const next = current + direction;
    if (next < 0) return;
    if (next >= list.length) {
      setHistory({ list, index: null, saved: "" });
      setText(saved, saved.length);
      return;
    }
    const text = list[next] ?? "";
    setHistory({ list, index: next, saved });
    setText(text, direction < 0 ? 0 : text.length);
  };

  const onKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    const el = e.currentTarget;
    const noSelection = el.selectionStart === el.selectionEnd;
    const action = keyAction(
      {
        key: e.key,
        shiftKey: e.shiftKey,
        ctrlKey: e.ctrlKey,
        metaKey: e.metaKey,
        altKey: e.altKey,
        composing: e.nativeEvent.isComposing,
      },
      {
        completing: completing && completion.options.length > 0,
        caretOnFirstLine: noSelection && !el.value.slice(0, el.selectionStart).includes("\n"),
        caretOnLastLine: noSelection && !el.value.slice(el.selectionEnd).includes("\n"),
        browsingHistory: history.index !== null,
        empty: el.value === "",
      },
    );
    if (action === "none") {
      if (e.key === "Escape" && completing && token !== null) {
        // Handled: only the list closes, not a dialog or drawer around (focus-trap.ts).
        e.preventDefault();
        setClosedAt(token.start);
      }
      return;
    }
    e.preventDefault();
    const count = completion.options.length;
    switch (action) {
      case "send":
        void send();
        return;
      case "complete-next":
        setActive((activeIndex + 1) % count);
        return;
      case "complete-prev":
        setActive((activeIndex - 1 + count) % count);
        return;
      case "complete-pick": {
        const option = completion.options[activeIndex];
        if (option !== undefined) pick(option);
        return;
      }
      case "complete-close":
        if (token !== null) setClosedAt(token.start);
        return;
      case "history-prev":
        browse(-1);
        return;
      case "history-next":
        browse(1);
        return;
    }
  };

  const onPaste = (e: ClipboardEvent<HTMLTextAreaElement>) => {
    const files = Array.from(e.clipboardData.files).filter(isAttachableImage);
    if (files.length === 0) return;
    // A screenshot comes as a file alone; copied web content brings text along: keep it.
    if (e.clipboardData.getData("text/plain") === "") e.preventDefault();
    void attach(files);
  };

  const onDrop = (e: DragEvent<HTMLDivElement>) => {
    setDragging(false);
    if (e.dataTransfer.files.length === 0) return;
    e.preventDefault();
    const files = Array.from(e.dataTransfer.files);
    const images = files.filter(isAttachableImage);
    const others = files.length - images.length;
    void attach(images).then(() => {
      if (others > 0) {
        setProblems((p) => [
          ...p,
          "Only images can be dropped here. Mention other files with @ to send a reference.",
        ]);
      }
    });
  };

  if (!canOperate) {
    return <p className="px-4 py-3 text-sm text-muted">This connection can only read.</p>;
  }

  const hasContent = !isEmptyDraft(draft);
  let placeholder = "Ask the agent";
  if (running) {
    placeholder = canSteer ? "Add to the running turn" : "The agent is working…";
  }
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: a drop zone for images; the file picker is the keyboard path.
    <div
      className="mx-auto flex max-w-3xl flex-col gap-2 px-4 py-3 short:gap-1.5 short:py-2"
      data-testid="composer"
      data-dragging={dragging || undefined}
      onDragOver={(e) => {
        if (!e.dataTransfer.types.includes("Files")) return;
        // Taken even when the agent accepts no images: otherwise the browser opens the
        // dropped file in place of the app, and the drafts go with it. The drop then says why
        // nothing was attached.
        e.preventDefault();
        if (canImages) setDragging(true);
      }}
      onDragLeave={() => setDragging(false)}
      onDrop={onDrop}
    >
      <AttachmentList
        draft={draft}
        disabled={sending}
        onRemoveImage={(id) =>
          setDraft((d) => ({ ...d, images: d.images.filter((i) => i.id !== id) }))
        }
        onRemoveMention={(path) => setDraft((d) => removeMention(d, path))}
      />
      <div className="relative">
        {completing ? (
          <CompletionList
            id={listId}
            state={completion}
            active={activeIndex}
            label={token?.kind === "command" ? "Commands" : "Files"}
            onPick={pick}
            onHover={setActive}
          />
        ) : null}
        <label htmlFor={boxId} className="sr-only">
          Prompt
        </label>
        <textarea
          id={boxId}
          ref={box}
          rows={2}
          className={
            "block w-full resize-none rounded-md border border-line bg-surface px-2.5 py-2 text-sm text-fg placeholder:text-muted focus:outline-2 focus:outline-accent" +
            (dragging ? " outline-2 outline-dashed outline-accent" : "")
          }
          placeholder={placeholder}
          value={draft.text}
          role="combobox"
          aria-expanded={completing && completion.options.length > 0}
          aria-controls={completing ? listId : undefined}
          aria-autocomplete="list"
          aria-activedescendant={
            completing && completion.options.length > 0
              ? optionDomId(listId, activeIndex)
              : undefined
          }
          aria-describedby={`${boxId}-help`}
          onChange={(e) => {
            setText(e.target.value);
            setCaret(e.target.selectionStart);
            setActive(0);
            if (history.index !== null) setHistory({ list: [], index: null, saved: "" });
          }}
          onSelect={(e) => setCaret(e.currentTarget.selectionStart)}
          onKeyDown={onKeyDown}
          onPaste={onPaste}
        />
      </div>
      <ComposerBar
        helpId={`${boxId}-help`}
        session={session}
        capabilities={capabilities}
        config={view.config ?? session.config}
        call={call}
        running={running}
        canSteer={canSteer}
        canImages={canImages}
        sending={sending}
        interrupting={interrupting}
        hasContent={hasContent}
        onAttach={() => filePicker.current?.click()}
        onSend={() => void send()}
        onInterrupt={() => void interrupt()}
      />
      <input
        ref={filePicker}
        type="file"
        accept="image/png,image/jpeg,image/gif,image/webp"
        multiple
        hidden
        data-testid="image-picker"
        onChange={(e) => {
          const files = Array.from(e.target.files ?? []);
          e.target.value = "";
          void attach(files);
        }}
      />
      {trustError !== null && project !== undefined && needsTrust(project) ? (
        <TrustRefusal project={project} what="Not sent" message={trustError} />
      ) : null}
      {error !== null ? (
        <p role="alert" className="text-xs text-danger">
          {error}
        </p>
      ) : null}
      {notice !== null || problems.length > 0 ? (
        <div role="status" className="text-xs text-muted">
          {notice !== null ? <p>{notice}</p> : null}
          {problems.map((p) => (
            <p key={p} className="text-warn">
              {p}
            </p>
          ))}
        </div>
      ) : null}
    </div>
  );
}

/**
 * `d` without what `sent` held: its text (what was typed after it while the send was out
 * stays; a draft changed in another way stays whole), its images, and the mentions the
 * remaining text no longer holds.
 */
export function withoutSent(d: Draft, sent: Draft): Draft {
  let text = d.text;
  if (d.text === sent.text) text = "";
  else if (sent.text !== "" && d.text.startsWith(sent.text)) {
    text = d.text.slice(sent.text.length).replace(/^[ \t]*\n?/, "");
  }
  return {
    text,
    images: d.images.filter((i) => !sent.images.includes(i)),
    mentions: d.mentions.filter((p) => !sent.mentions.includes(p) || text.includes(`@${p}`)),
  };
}

/** Removes a mentioned file: from the list, and its `@path` from the text. */
function removeMention(d: Draft, path: string): Draft {
  const escaped = path.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const text = d.text.replace(new RegExp(`(^|\\s)@${escaped}(?: |(?=\\s)|$)`, "g"), "$1");
  return { ...d, text, mentions: d.mentions.filter((p) => p !== path) };
}
