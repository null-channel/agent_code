// Asks before `:restart` stops the older server on this computer while sessions are at work
// in it. As the app's own confirmations: Cancel, the safe answer, has the focus, Tab stays
// inside, Escape (and `q` under the Vim keys) cancels, and the focus goes back where it was.

import { useFocusTrap } from "@agentcode/web";
import { useId, useRef } from "react";

const button =
  "rounded-md border border-line bg-surface px-3 py-1.5 text-sm hover:bg-raised disabled:opacity-50";

export function RestartConfirm({
  busy,
  onCancel,
  onConfirm,
}: {
  /** Sessions at work in the older server; the dialog is shown while this is not null. */
  readonly busy: number | null;
  readonly onCancel: () => void;
  readonly onConfirm: () => void;
}) {
  const titleId = useId();
  const textId = useId();
  const panel = useRef<HTMLDivElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  useFocusTrap(busy !== null, panel, { onEscape: onCancel, initialFocus: () => cancel.current });
  if (busy === null) return null;
  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4">
      <div
        ref={panel}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        aria-describedby={textId}
        tabIndex={-1}
        data-desktop-restart-confirm=""
        className="flex max-h-full w-full max-w-lg flex-col gap-3 overflow-auto rounded-lg border border-line bg-surface p-5 text-fg shadow-xl outline-none"
      >
        <h2 id={titleId} className="text-base font-semibold">
          Restart the server on this computer?
        </h2>
        <p id={textId} className="text-sm">
          It is from an older version of the app. Restarting it interrupts{" "}
          {busy === 1 ? "1 session" : `${busy} sessions`} at work.
        </p>
        <div className="flex justify-end gap-2">
          <button
            ref={cancel}
            type="button"
            className={`${button} border-accent font-medium`}
            onClick={onCancel}
          >
            Cancel
          </button>
          <button type="button" className={button} onClick={onConfirm}>
            Restart server
          </button>
        </div>
      </div>
    </div>
  );
}
