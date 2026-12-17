// The row under the prompt: the pickers, the image button, and Send, Steer or Interrupt.
// There is no line of help about the keys: Enter sends and Shift+Enter adds a line, and the
// box does not say so.

import type { SessionView } from "@agentcode/client";
import type { Capabilities, Session, SessionConfig } from "@agentcode/protocol";
import { Button, IconButton, Tooltip, useFocusRescue } from "../../common";
import type { Call } from "../../extensions/types";
import { Pickers } from "./Pickers";
import { PlanPopover } from "./PlanPopover";
import { focusPrompt } from "./request-state";

export function ComposerBar({
  view,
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
  readonly view: SessionView;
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
  // Send becomes Interrupt and Steer as a turn starts, and back as it ends: the focus on the
  // button that went goes to the prompt, not to the page.
  const actions = useFocusRescue<HTMLDivElement>(() => focusPrompt(session.id));

  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
      <Pickers
        sessionId={session.id}
        capabilities={capabilities}
        config={config}
        call={call}
        disabled={false}
      />
      {canImages ? (
        <IconButton icon="attach" size="sm" label="Attach images" onClick={onAttach} />
      ) : null}
      <div ref={actions} className="ml-auto flex min-w-0 flex-wrap items-center justify-end gap-2">
        <PlanPopover view={view} />
        {running ? (
          <Button icon="stop" disabled={interrupting} onClick={onInterrupt}>
            {interrupting ? "Stopping…" : "Interrupt"}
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
              {sending ? "Sending…" : "Steer"}
            </Button>
          </Tooltip>
        ) : null}
        {running ? null : (
          <Button variant="primary" icon="send" disabled={sending || !hasContent} onClick={onSend}>
            {sending ? "Sending…" : "Send"}
          </Button>
        )}
      </div>
    </div>
  );
}
