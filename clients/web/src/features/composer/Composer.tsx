// The composer: a prompt box that grows with its text, images (paste, drop, file picker)
// when the agent accepts them, `@file` mentions completed through `fs/search` and sent as
// file references, `/commands` the agent advertises, a history of sent prompts and a draft
// per session. While a turn runs the send button becomes Interrupt; where the agent can be
// steered, sending adds to the running turn. Errors show here and never lose the draft. A
// prompt typed on the project's page before the session existed is sent when the composer
// first appears. With the Vim keys on the box is the prompt editor (PromptBox.tsx).

import { type DragEvent, useEffect, useId, useRef, useState } from "react";
import {
  hasCapability,
  hasScope,
  isTrustRefusalFor,
  needsTrust,
  TrustRefusal,
  takeFirstPrompt,
  useProject,
} from "../../common";
import type { VimMode } from "../../common/editor";
import { focusMainArea } from "../../common/hooks/focus";
import { useKeyEngine, useKeysEnabled } from "../../common/hooks/keys";
import { AttachmentList } from "../../common/prompt/AttachmentList";
import { isAttachableImage, pastedImages, readImages } from "../../common/prompt/attachments";
import { draftBlocks, draftBytes, formatBytes, PROMPT_BUDGET } from "../../common/prompt/blocks";
import { type Draft, EMPTY_DRAFT, isEmptyDraft } from "../../common/prompt/draft";
import { QUESTIONS } from "../../common/questions";
import type { SessionFeatureProps } from "../../extensions/types";
import { CompletionList, optionDomId } from "./CompletionList";
import { ComposerBar } from "./ComposerBar";
import { type CompletionOption, completionAt, useCompletion } from "./completion";
import { useComposerKeys } from "./composer-keys";
import { loadDraft, removeMention, saveDraft, withoutAttachments, withoutSent } from "./draft";
import { describeError } from "./errors";
import { pushHistory, useHistoryBrowse } from "./history";
import { PromptBox, type PromptBoxHandle } from "./PromptBox";
import type { KeyAction } from "./prompt-keys";
import { registerPrompt } from "./request-state";

export { withoutSent } from "./draft";

export function Composer(props: SessionFeatureProps) {
  // A new session is a new composer: its own draft, caret and errors.
  return <SessionComposer key={props.session.id} {...props} />;
}

function SessionComposer({ view, session, capabilities, call, scopes }: SessionFeatureProps) {
  const sessionId = session.id;
  const ids = useId();
  const boxId = `prompt-${ids}`;
  const listId = `completion-${ids}`;
  const box = useRef<PromptBoxHandle>(null);
  const filePicker = useRef<HTMLInputElement>(null);
  const pendingCaret = useRef<number | null>(null);

  const [draft, setDraftState] = useState<Draft>(() => loadDraft(sessionId));
  const [caret, setCaret] = useState(draft.text.length);
  // The prompt editor's Vim mode: completion is offered while typing (INSERT) only.
  const [mode, setMode] = useState<VimMode>("insert");
  const [closedAt, setClosedAt] = useState<number | null>(null);
  const [active, setActive] = useState(0);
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
  const vim = useKeysEnabled();
  const keys = useKeyEngine();

  const setDraft = (next: Draft | ((d: Draft) => Draft)) => {
    setDraftState((prev) => {
      const value = typeof next === "function" ? next(prev) : next;
      saveDraft(sessionId, value);
      return value;
    });
  };

  // Completion: the token at the caret, unless the person closed it there.
  const questions = session.project_id === QUESTIONS;
  const rawToken = questions ? null : completionAt(draft.text, caret);
  const token =
    rawToken !== null &&
    rawToken.start !== closedAt &&
    (!vim || mode === "insert") &&
    (rawToken.kind === "mention" || capabilities.commands.length > 0)
      ? rawToken
      : null;
  const completion = useCompletion(token, capabilities.commands, call, sessionId);
  const completing = token !== null && (completion.options.length > 0 || completion.note !== null);
  const activeIndex = Math.min(active, Math.max(0, completion.options.length - 1));

  // Place the caret after a programmatic change (the box has its new text by now).
  // biome-ignore lint/correctness/useExhaustiveDependencies: when the text changes.
  useEffect(() => {
    if (pendingCaret.current === null) return;
    box.current?.setCaret(pendingCaret.current);
    pendingCaret.current = null;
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
  const history = useHistoryBrowse(draft.text, setText);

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
      history.reset();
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

  const { removeAttachments } = useComposerKeys({
    box,
    draft,
    clearAttachments: () => setDraft(withoutAttachments),
    attach: canImages && !sending ? () => filePicker.current?.click() : null,
    view,
  });

  // A prompt typed on the project's page before this session existed: it goes in the box and
  // is sent as the session's first turn, so a failure shows here with the text kept.
  // biome-ignore lint/correctness/useExhaustiveDependencies: once, when the composer appears.
  useEffect(() => {
    const first = takeFirstPrompt(sessionId);
    if (first === null) return;
    setDraft(first);
    void sendDraft(first);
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

  const onAction = (action: KeyAction) => {
    const count = completion.options.length;
    switch (action) {
      case "send":
        void send();
        return;
      case "latest":
        // Leave the editor immediately, even if the timeline is empty or still drawing.
        focusMainArea();
        keys.run("latest");
        return;
      case "stop":
        // The session's own `:stop` (features never import each other).
        keys.run("stop");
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
        history.browse(-1);
        return;
      case "history-next":
        history.browse(1);
        return;
      case "none":
        return;
    }
  };

  const onPaste = (e: ClipboardEvent) => {
    const files = pastedImages(e);
    void attach(files);
  };

  const onDrop = (e: DragEvent<HTMLDivElement>) => {
    setDragging(false);
    if (e.dataTransfer.files.length === 0) return;
    e.preventDefault();
    if (questions) {
      setProblems(["Questions accepts only text."]);
      return;
    }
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
  let placeholder = questions ? "Ask a follow-up question" : "Ask the agent";
  if (running) {
    placeholder = canSteer ? "Add to the running turn" : "The agent is working…";
  }
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: a drop zone for images; the file picker is the keyboard path.
    <div
      className="mx-auto flex w-full max-w-3xl flex-col gap-2 px-4 py-3 short:gap-1.5 short:py-2"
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
      <div className="ac-prompt-field relative">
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
        <PromptBox
          handle={box}
          vim={vim}
          id={boxId}
          text={draft.text}
          placeholder={placeholder}
          dragging={dragging}
          list={completing ? { id: listId, active: optionDomId(listId, activeIndex) } : null}
          completing={completing && completion.options.length > 0}
          browsingHistory={history.browsing}
          onText={(text, at) => {
            setText(text);
            setCaret(at);
            setActive(0);
            history.reset();
          }}
          onCaret={setCaret}
          onMode={setMode}
          onAction={onAction}
          onRemoveAttachments={removeAttachments}
          onPaste={onPaste}
        />
      </div>
      <ComposerBar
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
