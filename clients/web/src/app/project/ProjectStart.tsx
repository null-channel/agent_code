// The page a project's name opens (`#/p/<project id>`): a prompt box that starts a session
// in the project. Typing a prompt and pressing Enter creates the session and sends the prompt
// as its first turn (the session's own prompt box sends it, so a failure shows there with the
// text kept); "Start session" with an empty box opens an empty session. The agent is the one
// the project's last session used, when it can still be started; beside it the model and
// effort it starts on, when the agent offers them. Below are the project's sessions. What
// can be set or looked up about the project (trust, archiving, archived sessions) is in its
// settings, reached from the menu here and in the sidebar.

import type { Project, ProjectId, SessionCreateParams } from "@agentcode/protocol";
import { type FormEvent, type KeyboardEvent, useEffect, useId, useRef, useState } from "react";
import { Button } from "../../common/components/Button";
import { cx } from "../../common/components/cx";
import { Link } from "../../common/components/Link";
import { Menu, type MenuItem } from "../../common/components/Menu";
import { RelativeTime } from "../../common/components/RelativeTime";
import { StatusDot } from "../../common/components/StatusBadge";
import { type EditorKey, PromptEditor, type PromptEditorHandle } from "../../common/editor";
import { queueFirstPrompt } from "../../common/first-prompt";
import { useAction } from "../../common/hooks/action";
import { useConnectionInfo, useServerView } from "../../common/hooks/app";
import { focusMainArea } from "../../common/hooks/focus";
import { paneAttrs, promptAttrs, rowAttrs, useKeysEnabled } from "../../common/hooks/keys";
import { Icon } from "../../common/icons/icons";
import { AttachmentList } from "../../common/prompt/AttachmentList";
import { pastedImages } from "../../common/prompt/attachments";
import { isEmptyDraft } from "../../common/prompt/draft";
import { Revealed } from "../../common/text/Revealed";
import { revealPlain } from "../../common/text/reveal";
import { useProjectAgents } from "../../common/trust/agents";
import { Exact } from "../../common/trust/ConfigPreview";
import { OriginBadge, TrustBanner, TrustRefusal } from "../../common/trust/TrustBanner";
import { errorMessage, isTrustRefusalFor } from "../../common/trust/trust";
import { navigate, pathOf, routeFocusesMain } from "../router";
import {
  AgentChoice,
  availabilityNote,
  defaultAgent,
  lastAgent,
  selectable,
} from "../session/AgentChoice";
import { StartPickers, useStartConfig } from "../session/StartPickers";
import { ProjectArchive } from "./ProjectArchive";
import { forgetProjectPrompt, useProjectPrompt } from "./project-prompt";

/** The tallest the prompt grows before it scrolls, in pixels (as in a session). */
const MAX_HEIGHT = 320;

/** Why session/create failed: a plain message, or the project's trust. */
type CreateError = { readonly text: string; readonly trust: boolean };

export function ProjectStart({ project }: { readonly project: Project }) {
  const view = useServerView();
  const info = useConnectionInfo();
  const ids = useId();
  const boxId = `start-${ids}`;
  const box = useRef<HTMLTextAreaElement>(null);
  // With the Vim keys on the box is the prompt editor (docs/keyboard.md 8).
  const vim = useKeysEnabled();
  const editor = useRef<PromptEditorHandle>(null);
  const prompt = useProjectPrompt(project.id);
  const { text, images } = prompt.draft;
  const [agentChoice, setAgent] = useState("");
  const [worktree, setWorktree] = useState(false);
  const [error, setError] = useState<CreateError | null>(null);
  const [busy, setBusy] = useState(false);

  const sessions = (view.sessionsByProject[project.id] ?? []).filter((s) => !s.archived);
  const projectAgents = useProjectAgents(project.id);
  // Until the project's own list arrives, the server-wide list.
  const agents = projectAgents.agents ?? view.agents;
  const usable = agents.filter(selectable);
  const agent = defaultAgent(agents, agentChoice, lastAgent(sessions));
  const chosen = agents.find((a) => a.id === agent);
  const startConfig = useStartConfig(chosen);
  // The probe describes the default model. With another model or an unknown capability,
  // the opened session checks the attachments before sending.
  const rejectsImages =
    chosen?.probe?.capabilities?.images === false &&
    startConfig.pickers.config?.model === undefined;
  const incompatibleImages = images.length > 0 && rejectsImages;
  const canOperate = info?.scopes.includes("operate") ?? false;
  const canWorktree =
    info?.server.capabilities.workspace.worktrees === true && project.git === true;
  // A refusal for lack of trust is over once the project is trusted.
  const trusted = project.trusted === true;
  useEffect(() => {
    if (trusted) setError((e) => (e?.trust === true ? null : e));
  }, [trusted]);

  // :project is a navigation command. Keep its history entry in app Normal mode.
  useEffect(() => {
    if (box.current !== null) box.current.focus({ preventScroll: true });
    else if (routeFocusesMain()) focusMainArea();
    else editor.current?.focus();
  }, []);

  // Grow with the text (the text area; the editor grows by itself).
  // biome-ignore lint/correctness/useExhaustiveDependencies: measures when the text or the box changes.
  useEffect(() => {
    const el = box.current;
    if (el === null) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, MAX_HEIGHT)}px`;
  }, [text, vim]);

  const setText = (value: string) => {
    prompt.update({ ...prompt.draft, text: value });
  };

  const onPaste = (event: ClipboardEvent) => {
    if (!canOperate || busy) return;
    const files = pastedImages(event);
    if (files.length === 0) return;
    if (rejectsImages) {
      setError({ text: "This agent does not accept images.", trust: false });
      return;
    }
    setError(null);
    prompt.attach(files);
  };

  const start = async () => {
    if (info === null || busy || !canOperate || incompatibleImages) return;
    if (agent === "") {
      setError({ text: "None of the agents can be started.", trust: false });
      return;
    }
    const params: SessionCreateParams = {
      project_id: project.id as ProjectId,
      agent_id: agent,
    };
    if (canWorktree && worktree) params.workspace = { mode: "worktree" };
    const config = startConfig.pickers.config;
    if (config !== undefined) params.config = config;
    setBusy(true);
    setError(null);
    try {
      if (prompt.pending !== null) {
        await prompt.pending;
        if (prompt.problems.length > 0) return;
      }
      const first = prompt.draft;
      if (first.images.length > 0 && rejectsImages) return;
      const { session } = await info.call("session/create", params);
      startConfig.remember();
      // The session's prompt box sends it when it appears.
      queueFirstPrompt(session.id, first);
      forgetProjectPrompt(project.id);
      navigate(pathOf("s", session.id));
    } catch (err) {
      const trust = await isTrustRefusalFor(info.call, err, project, agent);
      setError({ text: errorMessage(err), trust });
    } finally {
      setBusy(false);
    }
  };

  // The editor's keys: Enter starts, in INSERT and in its NORMAL mode (not while Vim keys are
  // half typed, nor in Visual mode); Ctrl-s from any mode. Shift+Enter adds a line.
  const onEditorKey = (k: EditorKey): boolean => {
    const ctrlS =
      k.ctrlKey && !k.altKey && !k.metaKey && !k.shiftKey && k.key.toLowerCase() === "s";
    const vims = k.mode.startsWith("visual") || (k.mode === "normal" && k.pending);
    const enter = k.key === "Enter" && !k.shiftKey && !k.altKey && !k.ctrlKey && !k.metaKey;
    if (!ctrlS && (vims || !enter)) return false;
    // An empty box starts nothing by accident; the button does, on purpose.
    if (!isEmptyDraft(prompt.draft) || prompt.pending !== null) void start();
    return true;
  };

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key !== "Enter" || e.shiftKey || e.altKey || e.ctrlKey || e.metaKey) return;
    // Enter that ends an input method's composition is not a send.
    if (e.nativeEvent.isComposing) return;
    e.preventDefault();
    // An empty box starts nothing by accident; the button does, on purpose.
    if (!isEmptyDraft(prompt.draft) || prompt.pending !== null) void start();
  };

  return (
    <div
      className="mx-auto flex w-full max-w-3xl flex-col gap-6 p-4 md:p-6"
      {...paneAttrs("project")}
    >
      <header className="flex items-start gap-2">
        <div className="flex min-w-0 flex-1 flex-col gap-1">
          <h1 className="flex items-center gap-2 text-lg font-semibold">
            <Icon name="folder" />
            <span className="min-w-0 break-words">
              <Revealed exact breaks text={project.name} />
            </span>
          </h1>
          <Exact text={project.root} className="text-muted" />
        </div>
        <ProjectMenu project={project} canOperate={canOperate} />
      </header>
      {project.archived === true ? <ProjectArchive projectId={project.id} archived /> : null}
      <form
        aria-label="New session"
        className="flex flex-col gap-2"
        onSubmit={(e: FormEvent) => {
          e.preventDefault();
          void start();
        }}
      >
        <TrustBanner projectId={project.id} className="rounded-md border" />
        {vim ? (
          <>
            <span id={`${boxId}-label`} className="text-sm font-semibold">
              New session
            </span>
            <PromptEditor
              handle={editor}
              value={text}
              rows={3}
              labelledBy={`${boxId}-label`}
              attributes={{ id: boxId }}
              className="block w-full rounded-md border border-line bg-surface focus-within:outline-2 focus-within:outline-accent"
              placeholder="What should the agent do in this project?"
              disabled={!canOperate || busy}
              onChange={(value) => setText(value)}
              onPaste={onPaste}
              onKey={onEditorKey}
            />
          </>
        ) : (
          <>
            <label htmlFor={boxId} className="text-sm font-semibold">
              New session
            </label>
            <textarea
              {...promptAttrs}
              id={boxId}
              ref={box}
              rows={3}
              className="block w-full resize-none rounded-md border border-line bg-surface px-2.5 py-2 text-sm text-fg placeholder:text-muted focus:outline-2 focus:outline-accent"
              placeholder="What should the agent do in this project?"
              value={text}
              disabled={!canOperate || busy}
              onChange={(e) => setText(e.target.value)}
              onPaste={(e) => onPaste(e.nativeEvent)}
              onKeyDown={onKeyDown}
            />
          </>
        )}
        <AttachmentList
          draft={prompt.draft}
          disabled={busy || !canOperate}
          onRemoveImage={(id) =>
            prompt.update({ ...prompt.draft, images: images.filter((image) => image.id !== id) })
          }
        />
        {prompt.problems.length > 0 ? (
          <p role="status" className="text-xs text-warn">
            {prompt.problems.join(" ")}
          </p>
        ) : null}
        {incompatibleImages ? (
          <p role="alert" className="text-xs text-danger">
            This agent does not accept images. Remove the attachments or choose another agent.
          </p>
        ) : null}
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
          {usable.length > 0 ? (
            <span className="inline-flex min-w-0 items-center gap-1.5">
              <label htmlFor={`${boxId}-agent`} className="text-xs text-muted">
                Agent
              </label>
              <select
                id={`${boxId}-agent`}
                value={agent}
                disabled={!canOperate || busy}
                className={cx(
                  "h-7 max-w-56 rounded-md border border-line bg-surface px-1.5 text-xs text-fg",
                  "focus:outline-2 focus:outline-accent",
                )}
                onChange={(e) => {
                  setAgent(e.target.value);
                  setError(null);
                }}
              >
                {agents.map((a) => {
                  const note = availabilityNote(a);
                  return (
                    <option key={a.id} value={a.id} disabled={!selectable(a)}>
                      {revealPlain(a.name)}
                      {note !== null ? ` (${note})` : ""}
                    </option>
                  );
                })}
              </select>
              {/* Where the chosen agent comes from: a project's own agent says so. */}
              {chosen !== undefined ? <OriginBadge origin={chosen.origin} /> : null}
            </span>
          ) : null}
          <StartPickers state={startConfig} disabled={!canOperate || busy} />
          {canWorktree ? (
            <label className="inline-flex items-center gap-1.5 text-xs text-muted">
              <input
                type="checkbox"
                checked={worktree}
                disabled={!canOperate || busy}
                onChange={(e) => setWorktree(e.target.checked)}
              />
              New git worktree
            </label>
          ) : null}
          <div className="ml-auto">
            <Button
              variant="primary"
              icon="send"
              type="submit"
              disabled={busy || info === null || !canOperate || agent === "" || incompatibleImages}
            >
              {busy ? "Starting…" : "Start session"}
            </Button>
          </div>
        </div>
        {/* No agent can be started: each one says why and what to do about it. */}
        {agents.length > 0 && usable.length === 0 ? (
          <>
            <p className="text-sm text-muted" data-testid="no-usable-agent">
              None of these agents can be started on this server yet; each one says why.
            </p>
            <AgentChoice agents={agents} value={agent} onChange={setAgent} />
          </>
        ) : null}
        {chosen !== undefined && availabilityNote(chosen) !== null && chosen.probe?.message ? (
          <p className="break-words text-xs text-muted" data-agent-why={chosen.id}>
            <Revealed text={chosen.probe.message} />
          </p>
        ) : null}
        {projectAgents.error !== null ? (
          <p className="text-xs text-muted">
            This project's agents could not be listed ({projectAgents.error}); showing the server's.
          </p>
        ) : null}
        {!canOperate && info !== null ? (
          <p className="text-sm text-muted">
            This connection cannot start sessions (no operate scope).
          </p>
        ) : null}
        {error?.trust ? (
          <TrustRefusal project={project} what="The session was not started" message={error.text} />
        ) : error !== null ? (
          <p role="alert" className="text-sm text-danger">
            {error.text}
          </p>
        ) : null}
      </form>
      <section aria-label="Sessions" className="flex flex-col gap-2">
        <h2 className="text-sm font-semibold">Sessions ({sessions.length})</h2>
        {sessions.length === 0 ? (
          <p className="text-sm text-muted">No sessions yet.</p>
        ) : (
          <ul className="flex flex-col">
            {sessions.map((s) => (
              <li key={s.id} {...rowAttrs(s.id, { copy: s.title ?? "Untitled session" })}>
                <Link
                  to={pathOf("s", s.id)}
                  className="flex items-center gap-2 rounded-md px-2 py-1.5 text-sm hover:bg-raised"
                >
                  <StatusDot status={s.status} />
                  <span className="min-w-0 flex-1 truncate">
                    <Revealed text={s.title ?? "Untitled session"} />
                  </span>
                  <span className="shrink-0 text-xs text-muted">
                    <RelativeTime ts={s.updated_at ?? s.created_at} />
                  </span>
                </Link>
              </li>
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}

/** The project's menu on its page: its settings, and archiving it. */
function ProjectMenu({
  project,
  canOperate,
}: {
  readonly project: Project;
  readonly canOperate: boolean;
}) {
  const info = useConnectionInfo();
  const archive = useAction();
  const items: (MenuItem | "separator")[] = [
    {
      id: "settings",
      label: "Project settings",
      icon: "settings",
      onSelect: () => navigate(pathOf("p", project.id, "settings")),
    },
  ];
  if (canOperate && project.archived !== true) {
    items.push("separator", {
      id: "archive",
      label: "Archive project",
      icon: "archive",
      disabled: archive.busy,
      onSelect: () => {
        if (info === null || archive.busy) return;
        void archive.run(() =>
          info.call("project/update", { project_id: project.id as ProjectId, archived: true }),
        );
      },
    });
  }
  return (
    <div className="flex shrink-0 flex-col items-end gap-1">
      <Menu
        label={<Icon name="more" />}
        ariaLabel={`More actions for ${project.name}`}
        align="end"
        triggerClassName="inline-flex h-8 w-8 items-center justify-center rounded-md text-muted hover:bg-raised hover:text-fg focus-visible:outline-2 focus-visible:outline-accent"
        items={items}
      />
      {archive.error !== null ? (
        <p role="alert" className="max-w-60 text-right text-xs text-danger">
          {archive.error}
        </p>
      ) : null}
    </div>
  );
}
