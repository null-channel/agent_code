import { useEffect, useRef, useState } from "react";
import { Button } from "../../common/components/Button";
import { SelectField } from "../../common/components/Field";
import { queueFirstPrompt } from "../../common/first-prompt";
import { useAction } from "../../common/hooks/action";
import { useConnectionInfo, useServerView } from "../../common/hooks/app";
import { paneAttrs, promptAttrs } from "../../common/hooks/keys";
import { Icon } from "../../common/icons/icons";
import { EMPTY_DRAFT } from "../../common/prompt/draft";
import { PromptPreview } from "../../common/prompt/PromptPreview";
import { QUESTIONS } from "../../common/questions";
import { useProjectAgents } from "../../common/trust/agents";
import { matchPath, navigate, pathOf, routeFocusesMain, usePath } from "../router";
import { AgentChoice, defaultAgent, lastAgent } from "../session/AgentChoice";
import { StartPickers, useStartConfig } from "../session/StartPickers";
import { blocksSessionStart } from "../session/start-config";
import { chatPath, UNGROUPED, useChatProjects } from "../sidebar/chat-projects";
import { useFold } from "../sidebar/folds";
import { ArchivedSessions } from "./ProjectArchive";

export function Questions() {
  const info = useConnectionInfo();
  const view = useServerView();
  const { agents, error } = useProjectAgents(QUESTIONS);
  const chats = useChatProjects();
  const selected = matchPath(`/p/${QUESTIONS}/chat/:folder`, usePath())?.folder;
  const project = chats.index.projects.find((p) => p.id === selected) ?? UNGROUPED;
  const fold = useFold(info?.server.server.id ?? null, `chat:${project.id}`);
  const [choice, setChoice] = useState("");
  const [text, setText] = useState("");
  const action = useAction();
  const box = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    if (!routeFocusesMain()) box.current?.focus({ preventScroll: true });
  }, []);
  const agent = defaultAgent(agents ?? [], choice, lastAgent(view.sessionsByProject[QUESTIONS]));
  const start = useStartConfig(agents?.find((a) => a.id === agent));
  const canAsk = info?.scopes.includes("operate") === true;
  const disabled =
    action.busy || !canAsk || !agent || !text.trim() || blocksSessionStart(start.pickers);

  function ask() {
    if (disabled || !info) return;
    void action.run(async () => {
      const { session } = await info.call("session/create", {
        project_id: QUESTIONS,
        agent_id: agent,
        workspace: { mode: "questions" },
        ...(start.pickers.config ? { config: start.pickers.config } : {}),
      });
      if (session.project_id !== QUESTIONS || (session.workspace.mode as string) !== "questions") {
        throw new Error("This server could not start a text-only conversation.");
      }
      if (project.id) chats.move(session.id, project.id);
      fold.setCollapsed(false);
      start.remember();
      queueFirstPrompt(session.id, { ...EMPTY_DRAFT, text });
      navigate(pathOf("s", session.id));
    });
  }

  return (
    <div
      className="mx-auto flex w-full max-w-3xl flex-col gap-6 p-4 md:p-6"
      {...paneAttrs("project")}
    >
      <header className="flex flex-col gap-1">
        <h1 className="flex items-center gap-2 text-lg font-semibold">
          <Icon name="chat" /> Questions
        </h1>
        <p className="text-sm text-muted">
          Ask without opening a workspace. The agent can only respond with text. It cannot read
          files, run commands, or use tools. Conversations are saved like other sessions.
        </p>
      </header>
      {canAsk ? (
        <form
          className="flex flex-col gap-3"
          onSubmit={(e) => {
            e.preventDefault();
            ask();
          }}
        >
          {chats.index.projects.length > 0 && (
            <SelectField
              label="Chat project"
              value={project.id}
              disabled={action.busy}
              onChange={(e) => navigate(chatPath(e.target.value), { replace: true })}
            >
              {[UNGROUPED, ...chats.index.projects].map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </SelectField>
          )}
          {action.busy && (
            <PromptPreview draft={{ ...EMPTY_DRAFT, text }} label="Starting conversation…" />
          )}
          <textarea
            disabled={action.busy}
            hidden={action.busy}
            {...promptAttrs}
            ref={box}
            aria-label="Your question"
            rows={4}
            className="block w-full resize-y rounded-md border border-line bg-surface px-3 py-2 text-sm text-fg placeholder:text-muted focus:outline-2 focus:outline-accent"
            placeholder="What would you like to know?"
            value={text}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => {
              if (e.key !== "Enter" || e.shiftKey || e.nativeEvent.isComposing) return;
              e.preventDefault();
              ask();
            }}
          />
          {error ? (
            <p role="alert" className="text-sm text-danger">
              {error}
            </p>
          ) : agents === null ? (
            <p role="status">Checking available agents…</p>
          ) : agents.length > 0 ? (
            <AgentChoice agents={agents} value={agent} onChange={setChoice} />
          ) : null}
          {agents !== null && !agent && (
            <p className="text-sm text-muted">
              Questions needs a compatible agent. Set up Claude Code 2.1.248 or later with the
              current bridge, or configure a native model provider and agent.
            </p>
          )}
          <div className="flex flex-wrap items-center gap-3">
            <StartPickers state={start} disabled={action.busy} />
            <Button
              className="ml-auto"
              variant="primary"
              type="submit"
              icon="send"
              disabled={disabled}
            >
              {action.busy ? "Starting…" : "Ask"}
            </Button>
          </div>
          {action.error && (
            <p role="alert" className="text-sm text-danger">
              {action.error}
            </p>
          )}
        </form>
      ) : (
        <p className="text-sm text-muted">This connection can only read.</p>
      )}
      <ArchivedSessions projectIds={[QUESTIONS]} />
    </div>
  );
}
