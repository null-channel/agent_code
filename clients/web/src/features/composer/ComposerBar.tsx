// The row under the prompt: the pickers, the image button, a line saying what sending does
// now, and Send, Steer or Interrupt.

import type { Capabilities, Session, SessionConfig } from "@agentcode/protocol";
import { Button, IconButton, Tooltip, useFocusRescue } from "../../common";
import type { Call } from "../../extensions/types";
import { Pickers } from "./Pickers";
import { focusPrompt } from "./request-state";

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
  readonly onAttach: () => void;
  readonly onSend: () => void;
  readonly onInterrupt: () => void;
}) {
  let help = "Enter sends, Shift+Enter adds a line.";
  if (running && canSteer) help = `The agent is working: sending adds to the running turn. ${help}`;
  else if (running) help = "The agent is working. Interrupt it, or send when the turn ends.";
  // Send becomes Interrupt and Steer as a turn starts, and back as it ends: the focus on the
  // button that went goes to the prompt, not to the page.
  const actions = useFocusRescue<HTMLDivElement>(() => focusPrompt(session.id));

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
        <div ref={actions} className="ml-auto flex items-center gap-2">
          {running ? (
            <Button icon="stop" disabled={interrupting} onClick={onInterrupt}>
              Interrupt
            </Button>
          ) : null}
          {running && canSteer ? (
            <Tooltip text="Add this to the running turn">
              <Button
                variant="primary"
                icon="send"
                disabled={sending || !hasContent}
                onClick={onSend}
              >
                Steer
              </Button>
            </Tooltip>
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
