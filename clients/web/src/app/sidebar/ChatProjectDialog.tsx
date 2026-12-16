import { useId, useState } from "react";
import { Button } from "../../common/components/Button";
import { Dialog } from "../../common/components/Dialog";
import { SelectField, TextField } from "../../common/components/Field";
import { useConnectionInfo } from "../../common/hooks/app";
import { type ChatProject, UNGROUPED, useChatProjects } from "./chat-projects";
import { useFold } from "./folds";

export type ChatAction =
  | { kind: "create" }
  | { kind: "rename" | "remove"; project: ChatProject }
  | { kind: "move"; sessionId: string };

export function ChatProjectDialog({ action, close }: { action: ChatAction; close: () => void }) {
  const chats = useChatProjects();
  const { projects, assignments } = chats.index;
  const current = action.kind === "move" ? (assignments.get(action.sessionId) ?? "") : "";
  const [target, setTarget] = useState(current);
  const [text, setText] = useState(action.kind === "rename" ? action.project.name : "");
  const name = text.trim();
  const form = useId();
  const creating = action.kind === "create" || (action.kind === "move" && target === "new");
  const naming = creating || action.kind === "rename";
  const duplicate =
    naming &&
    [...projects, UNGROUPED].some(
      (p) =>
        (action.kind !== "rename" || action.project.id !== p.id) &&
        p.name.toLowerCase() === name.toLowerCase(),
    );
  const disabled = naming ? !name || duplicate : action.kind === "move" && current === target;
  const fold = useFold(useConnectionInfo()?.server.server.id ?? null, `chat:${target}`);
  const removing = action.kind === "remove";
  const [title, button] = (
    {
      create: ["New chat project", "Create"],
      rename: ["Rename chat project", "Save"],
      remove: ["Remove chat project", "Remove"],
      move: ["Move chat", "Move"],
    } as const
  )[action.kind];
  function submit() {
    if (disabled) return;
    let id = target;
    if (creating) {
      id = crypto.getRandomValues(new Uint32Array(4)).join("-");
      chats.save({ id, name });
    }
    if (action.kind === "rename") chats.save({ id: action.project.id, name });
    if (action.kind === "remove") chats.remove(action.project.id);
    if (action.kind === "move") {
      chats.move(action.sessionId, id);
      if (!creating) fold.setCollapsed(false);
    }
    close();
  }
  return (
    <Dialog
      open
      title={title}
      onClose={close}
      description={
        action.kind === "remove"
          ? `Chats in “${action.project.name}” will move to Ungrouped. All conversations will be kept.`
          : "Chat projects organize text-only conversations on this device. They give the agent no file access."
      }
      footer={
        <>
          <Button onClick={close}>Cancel</Button>
          <Button
            type="submit"
            form={form}
            variant={removing ? "danger" : "primary"}
            disabled={disabled}
          >
            {button}
          </Button>
        </>
      }
    >
      <form
        id={form}
        className="flex flex-col gap-3"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        {action.kind === "move" && (
          <SelectField
            label="Chat project"
            value={target}
            onChange={(e) => setTarget(e.target.value)}
          >
            {[UNGROUPED, ...projects].map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
            <option value="new">New chat project…</option>
          </SelectField>
        )}
        {naming && (
          <TextField
            label="Project name"
            maxLength={100}
            value={text}
            onChange={(e) => setText(e.target.value)}
            onFocus={(e) => e.currentTarget.select()}
            error={duplicate ? "Choose a different project name." : null}
          />
        )}
      </form>
    </Dialog>
  );
}
