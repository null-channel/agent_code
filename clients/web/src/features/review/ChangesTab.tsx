// PLACEHOLDER changes tab, to be replaced by work package A8: the session's whole diff
// (`workspace/diff` from start to now) as a plain list of files with their unified diffs.
// Shown only when the server takes checkpoints.

import type { FileDiff } from "@agentcode/protocol";
import { useEffect, useState } from "react";
import { CodeBlock } from "../../common/code/CodeBlock";
import { Button } from "../../common/components/Button";
import type { SessionFeatureProps } from "../../extensions/types";

export function ChangesTab({ session, call, view }: SessionFeatureProps) {
  const [files, setFiles] = useState<FileDiff[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [nonce, setNonce] = useState(0);
  const lastTurn = view.turns[view.turns.length - 1]?.turn.status;

  useEffect(() => {
    void nonce;
    void lastTurn;
    let live = true;
    call("workspace/diff", { session_id: session.id }).then(
      (r) => {
        if (live) setFiles(r.files);
      },
      (err: unknown) => {
        if (live) setError(err instanceof Error ? err.message : String(err));
      },
    );
    return () => {
      live = false;
    };
  }, [call, session.id, nonce, lastTurn]);

  return (
    <div className="mx-auto flex max-w-4xl flex-col gap-3 p-4">
      <div className="flex items-center gap-2">
        <h2 className="flex-1 text-sm font-semibold">Changes since the session started</h2>
        <Button size="sm" icon="refresh" onClick={() => setNonce((n) => n + 1)}>
          Refresh
        </Button>
      </div>
      {error !== null ? (
        <p role="alert" className="text-sm text-danger">
          {error}
        </p>
      ) : null}
      {files === null && error === null ? <p className="text-sm text-muted">Loading…</p> : null}
      {files !== null && files.length === 0 ? (
        <p className="text-sm text-muted">No changes.</p>
      ) : null}
      {files?.map((f) => (
        <section key={f.path} aria-label={f.path}>
          <p className="font-mono text-xs">
            {f.change} {f.path} +{f.added} -{f.removed}
          </p>
          {f.binary ? (
            <p className="text-xs text-muted">Binary file</p>
          ) : (
            <CodeBlock code={f.unified} language="diff" />
          )}
        </section>
      ))}
    </div>
  );
}
