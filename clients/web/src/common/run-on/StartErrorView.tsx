// Why a session was not started: the project's trust (with the trust dialog), or the
// server's message with what it added (the end of what `git` printed, for a clone).

import { TrustRefusal } from "../trust/TrustBanner";
import type { StartError } from "./start";

export function StartErrorView({ error }: { readonly error: StartError | null }) {
  if (error === null) return null;
  if (error.trust && error.project !== undefined) {
    return (
      <TrustRefusal
        project={error.project}
        what="The session was not started"
        message={error.text}
      />
    );
  }
  return (
    <div role="alert" className="flex flex-col gap-1 text-sm text-danger">
      <p>{error.text}</p>
      {error.detail !== undefined ? (
        <pre className="max-h-40 overflow-auto whitespace-pre-wrap break-words text-xs text-muted">
          {error.detail}
        </pre>
      ) : null}
    </div>
  );
}

/** What the start button says while it works. */
export function busyLabel(phase: "cloning" | "starting" | null, computer: string): string | null {
  if (phase === "cloning") return `Cloning to ${computer}…`;
  if (phase === "starting") return "Starting…";
  return null;
}
