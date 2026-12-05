// The screen shown when the agentcode program is neither shipped with the app nor on PATH,
// and no local server is running: what is missing, where the app looked, and how to get it.
// It comes before the web app, so the Vim keys are not there: the focus starts on its one
// action, which Enter or Space takes, and Escape takes it too (it leaves this screen for the
// app, as Escape leaves a dialog).

import { useEffect, useRef } from "react";
import type { DesktopInfo } from "./context";

export function MissingBinary({
  info,
  reason,
  onContinue,
}: {
  readonly info: DesktopInfo;
  /** Why the local server could not be reached. */
  readonly reason: string;
  readonly onContinue: () => void;
}) {
  const action = useRef<HTMLButtonElement>(null);
  // Once only, however many keys arrive before the screen is gone.
  const done = useRef(false);
  const go = useRef(() => {});
  go.current = () => {
    if (done.current) return;
    done.current = true;
    onContinue();
  };
  useEffect(() => {
    action.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented || e.isComposing) return;
      if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
      e.preventDefault();
      go.current();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);
  return (
    <main className="mx-auto flex min-h-screen max-w-2xl flex-col justify-center gap-4 p-8 text-fg">
      <h1 className="text-xl font-semibold">The agentcode program was not found</h1>
      <p>
        This app shows agentcode servers. To run a server on this computer it starts the{" "}
        <code className="font-mono">agentcode</code> program, which a packaged app carries beside
        itself. This copy does not, and there is none on your{" "}
        <code className="font-mono">PATH</code>.
      </p>
      <div>
        <p className="text-sm text-muted">Where it looked:</p>
        <ul className="mt-1 list-inside list-disc font-mono text-xs text-muted">
          {info.searched.map((p) => (
            <li key={p}>{p}</li>
          ))}
          {info.searched.length === 0 ? <li>nowhere: PATH is empty</li> : null}
        </ul>
      </div>
      <div>
        <p className="font-medium">To fix it, either</p>
        <ul className="mt-1 list-inside list-disc text-sm">
          <li>
            install agentcode so that <code className="font-mono">agentcode</code> is on your PATH
            (from a source checkout:{" "}
            <code className="font-mono">cargo install --locked --path crates/ac-cli</code>), or
          </li>
          <li>use a packaged build of this app, which ships the program,</li>
        </ul>
        <p className="mt-1 text-sm">then restart the app.</p>
        <p className="mt-2 text-xs text-muted">
          An app started from the desktop may not see the PATH your shell sets up (on macOS it sees
          only the system directories, and <code className="font-mono">cargo install</code> puts the
          program in <code className="font-mono">~/.cargo/bin</code>). If{" "}
          <code className="font-mono">agentcode</code> works in a terminal but is not found here,
          start the app from that terminal, or link the program into one of the places listed above.
        </p>
      </div>
      <p className="text-sm text-muted">The local server: {reason}</p>
      <div>
        <button
          ref={action}
          type="button"
          className="rounded-md border border-line bg-surface px-3 py-1.5 text-sm hover:bg-raised"
          onClick={() => go.current()}
        >
          Continue with servers on other machines
        </button>
      </div>
    </main>
  );
}
