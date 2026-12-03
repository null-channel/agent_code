// The row under the prompt: the pickers, the image button, the Enter setting, a line saying
// what sending does now, and Send, Steer or Interrupt.

import type { Capabilities, Session, SessionConfig } from "@agentcode/protocol";
import { Button, IconButton } from "../../common";
import type { Call } from "../../extensions/types";
import { Pickers } from "./Pickers";
import type { EnterMode } from "./prefs";

export function ComposerBar({
  helpId,
  session,
  capabilities,
  config,
  call,
  running,
  canSteer,
  canImages,
  sending,
  interrupting,
  hasContent,
  enterMode,
  onEnterMode,
  onAttach,
  onSend,
  onInterrupt,
}: {
  readonly helpId: string;
  readonly session: Session;
  readonly capabilities: Capabilities;
  readonly config: SessionConfig;
  readonly call: Call;
  readonly running: boolean;
  readonly canSteer: boolean;
  readonly canImages: boolean;
  readonly sending: boolean;
  readonly interrupting: boolean;
  readonly hasContent: boolean;
  readonly enterMode: EnterMode;
  readonly onEnterMode: (mode: EnterMode) => void;
  readonly onAttach: () => void;
  readonly onSend: () => void;
  readonly onInterrupt: () => void;
}) {
  const sendKey = enterMode === "send" ? "Enter" : "Shift+Enter";
  const newlineKey = enterMode === "send" ? "Shift+Enter" : "Enter";
  let help = `${sendKey} sends, ${newlineKey} adds a line.`;
  if (running && canSteer) help = `The agent is working: sending adds to the running turn. ${help}`;
  else if (running) help = "The agent is working. Interrupt it, or send when the turn ends.";

  return (
    <div className="flex flex-col gap-1">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        <Pickers
          sessionId={session.id}
          capabilities={capabilities}
          config={config}
          call={call}
          disabled={false}
        />
        {canImages ? (
          <IconButton
            icon="attach"
            size="sm"
            label="Attach images"
            disabled={sending}
            onClick={onAttach}
          />
        ) : null}
        <label className="inline-flex items-center gap-1 text-xs text-muted">
          <input
            type="checkbox"
            checked={enterMode === "send"}
            onChange={(e) => onEnterMode(e.target.checked ? "send" : "newline")}
          />
          Enter sends
        </label>
        <div className="ml-auto flex items-center gap-2">
          {running ? (
            <Button icon="stop" disabled={interrupting} onClick={onInterrupt}>
              Interrupt
            </Button>
          ) : null}
          {running && canSteer ? (
            <Button
              variant="primary"
              icon="send"
              title="Add this to the running turn"
              disabled={sending || !hasContent}
              onClick={onSend}
            >
              Steer
            </Button>
          ) : null}
          {running ? null : (
            <Button
              variant="primary"
              icon="send"
              disabled={sending || !hasContent}
              onClick={onSend}
            >
              Send
            </Button>
          )}
        </div>
      </div>
      {/* On a short window only screen readers get it: the conversation needs the room. */}
      <p id={helpId} className="text-xs text-muted short:sr-only">
        {help}
      </p>
    </div>
  );
}
