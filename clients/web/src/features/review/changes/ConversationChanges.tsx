// A running turn can stream individual tool patches before its workspace checkpoint exists.
// Keep the newest reported patch for each path, then use the checkpoint for the net change.
import { isRpcError, type TurnView } from "@agentcode/client";
import type { AnyItem, FileDiff } from "@agentcode/protocol";
import { isKnownItem } from "@agentcode/protocol";
import { useMemo, useState } from "react";
import { Button } from "../../../common/components/Button";
import { useConnectionInfo } from "../../../common/hooks/app";
import { rowAttrs } from "../../../common/hooks/keys";
import type { SessionFeatureProps } from "../../../extensions/types";
import { DiffBody, LineCounts } from "../diff/DiffView";
import { PushControl } from "../push/PushControl";
import { connectionKey, isNoCheckpoints } from "../shared/load";
import { LoadState, Muted } from "../shared/ui";
import { useReviewDiff } from "./Comparison";
import { turnName } from "./turns";

type PreviewFile = FileDiff & { readonly truncated?: boolean };

function reportedFiles(items: readonly AnyItem[], root: string): PreviewFile[] {
  // Tools can report either form. Use the same relative path as the checkpoint diff.
  const prefix = root.endsWith("/") ? root : `${root}/`;
  const files = new Map<string, PreviewFile>();
  for (const item of items) {
    if (!isKnownItem(item) || item.kind !== "tool_call") continue;
    for (const block of item.content) {
      if (block.type === "diff") {
        const path = block.path.startsWith(prefix) ? block.path.slice(prefix.length) : block.path;
        files.set(path, { ...block, path, binary: false, change: "" });
      }
    }
  }
  return [...files.values()];
}

function FilePreview({ files }: { files: readonly PreviewFile[] }) {
  const [path, setPath] = useState<string | null>(null);
  const file = files.find((f) => f.path === path) ?? files[0];
  if (file === undefined) return null;
  return (
    <>
      <fieldset aria-label="Changed files" className="flex flex-wrap gap-1">
        {files.map((f) => (
          <button
            type="button"
            key={f.path}
            {...rowAttrs(f.path, { copy: f.path })}
            className="max-w-full truncate rounded border border-line px-2 py-1 font-mono text-xs hover:bg-raised aria-pressed:border-accent aria-pressed:bg-raised"
            title={f.path}
            aria-pressed={f === file}
            onFocus={() => setPath(f.path)}
            onClick={() => setPath(f.path)}
          >
            {f.path}
          </button>
        ))}
      </fieldset>
      <div className="flex flex-wrap items-baseline gap-2 text-xs">
        <span className="min-w-0 font-mono break-all">
          {file.old_path ? `${file.old_path} → ` : ""}
          {file.path}
        </span>
        <LineCounts added={file.added} removed={file.removed} />
      </div>
      {file.truncated ? <Muted>The tool shortened this patch.</Muted> : null}
      <DiffBody key={file.path} file={file} />
    </>
  );
}

export function ConversationChanges(props: SessionFeatureProps) {
  const latest = props.view.turns.findLast((tv) => tv.turn.rewound_at === undefined);
  const connection = connectionKey(useConnectionInfo());
  return (
    <div className="flex min-w-0 flex-col gap-3 p-4">
      <div className="flex flex-wrap items-baseline gap-2">
        <h2 className="text-sm font-semibold">Turn changes</h2>
        {latest && <span className="text-xs text-muted">{turnName(latest.turn)}</span>}
        <span className="flex-1" />
        <PushControl {...props} />
      </div>
      {latest ? (
        <TurnDiff
          key={JSON.stringify([connection, latest.turn.id])}
          latest={latest}
          root={props.session.workspace.path}
          call={props.call}
          checkpoints={props.serverCapabilities.workspace.checkpoints}
        />
      ) : (
        <Muted>File changes will appear here.</Muted>
      )}
    </div>
  );
}

function TurnDiff({
  latest,
  root,
  call,
  checkpoints,
}: {
  latest: TurnView;
  root: string;
  call: SessionFeatureProps["call"];
  checkpoints: boolean;
}) {
  const { turn, items } = latest;
  const checkpoint =
    checkpoints && turn.checkpoint?.before !== undefined ? turn.checkpoint.after : undefined;
  const { diff, reload, chooser, branch } = useReviewDiff(checkpoint ?? null, call, {
    session_id: turn.session_id,
    from: turn.id,
    to: turn.id,
  });
  const reported = useMemo(() => reportedFiles(items, root), [items, root]);
  const complete = checkpoint !== undefined && diff.state === "ok";
  const files = complete ? diff.value.files : reported;
  const error = diff.state === "error" ? diff.error : undefined;
  const missingId = isRpcError(error, "not_found") ? error.data?.id : undefined;
  const unavailable =
    isNoCheckpoints(error) ||
    (missingId !== undefined &&
      (missingId === turn.checkpoint?.before || missingId === turn.checkpoint?.after));
  return (
    <>
      {chooser}
      {unavailable ? (
        <Muted>
          The full diff is unavailable because this workspace is missing a checkpoint for this turn.
        </Muted>
      ) : (
        <LoadState loaded={diff} what="turn changes" />
      )}
      {diff.state === "error" && !unavailable && (
        <Button size="sm" onClick={reload}>
          Retry
        </Button>
      )}
      {files.length > 0 ? (
        <>
          {!complete && <Muted>Latest tool patch for each file</Muted>}
          <FilePreview files={files} />
        </>
      ) : complete ? (
        <Muted>{branch ? "No branch changes." : "No files changed in this turn."}</Muted>
      ) : checkpoint === undefined ? (
        <Muted>
          {turn.status === "running"
            ? "Waiting for file changes…"
            : "No file changes were reported for this turn."}
        </Muted>
      ) : null}
    </>
  );
}
