import type { FileDiff, SessionId } from "@agentcode/protocol";
import { useState } from "react";
import {
  type Comparison,
  reviewDiff,
  useReviewDiff,
} from "../../features/review/changes/Comparison";
import { DIFF_CHUNK, DIFF_LINE_LIMIT } from "../../features/review/diff/limits";
import { useLoad } from "../../features/review/shared/load";
import type { Active } from "../connection";

const FILE_PAGE = 40;

export function SessionDiff({
  client,
  sessionId,
  snapshot,
}: {
  client: Active["client"];
  sessionId: SessionId;
  snapshot: string;
}) {
  const { diff, chooser, branch, comparison } = useReviewDiff(snapshot, client.call.bind(client), {
    session_id: sessionId,
    from: "start",
    to: "now",
  });
  const [limit, setLimit] = useState(FILE_PAGE);

  return (
    <section className="mobile-review-section">
      <h3>{branch ? "Branch changes" : "Changes since session start"}</h3>
      {chooser}
      {diff.state === "loading" && <p role="status">Loading diff…</p>}
      {diff.state === "error" && (
        <p role="status">The server couldn’t provide a session diff. Refresh to try again.</p>
      )}
      {diff.state === "ok" &&
        (diff.value.files.length === 0 ? (
          <p>{branch ? "No branch changes." : "No changes since the first checkpoint."}</p>
        ) : (
          <>
            {diff.value.files.slice(0, limit).map((file) => (
              <FilePatch
                key={JSON.stringify([comparison, file.path])}
                comparison={comparison}
                file={file}
                client={client}
                sessionId={sessionId}
              />
            ))}
            {limit < diff.value.files.length && (
              <button type="button" onClick={() => setLimit(limit + FILE_PAGE)}>
                Show more files
              </button>
            )}
          </>
        ))}
    </section>
  );
}

function FilePatch({
  comparison,
  file,
  client,
  sessionId,
}: {
  file: FileDiff;
  comparison: Comparison;
  client: Active["client"];
  sessionId: SessionId;
}) {
  const [open, setOpen] = useState(false);
  const [narrow, setNarrow] = useState(false);
  const [limit, setLimit] = useState(DIFF_LINE_LIMIT);
  const [full, retry] = useLoad(narrow ? file.path : null, () =>
    reviewDiff(
      client.call.bind(client),
      {
        session_id: sessionId,
        from: "start",
        to: "now",
        paths: file.old_path ? [file.old_path, file.path] : [file.path],
      },
      comparison,
    ),
  );
  const patch =
    full.state === "ok" ? full.value.files.find((entry) => entry.path === file.path) : file;
  const lines = open && patch ? patch.unified.replace(/\n$/, "").split("\n") : [];
  const incomplete = patch?.unified.includes("[diff omitted:");

  return (
    <details className="mobile-review-file" onToggle={(event) => setOpen(event.currentTarget.open)}>
      <summary>
        <code dir="auto">{file.path}</code>
        <small>
          {file.change} · <span className="mobile-review-add">+{file.added}</span>{" "}
          <span className="mobile-review-delete">−{file.removed}</span>
        </small>
      </summary>
      {open && (
        <div className="mobile-review-patch">
          {file.old_path && (
            <p>
              Renamed from <code dir="auto">{file.old_path}</code>
            </p>
          )}
          {!patch ? (
            <p>This file has no session diff now. Refresh to check the current changes.</p>
          ) : patch.binary ? (
            <p>Binary file</p>
          ) : !patch.unified ? (
            <p>No text diff</p>
          ) : (
            <pre dir="ltr">
              {lines.slice(0, limit).map((line, index) => (
                <span
                  // biome-ignore lint/suspicious/noArrayIndexKey: The index is the stable offset in this patch.
                  key={index}
                  data-line={line.startsWith("+++") || line.startsWith("---") ? "" : line[0]}
                >
                  {line || "\u00a0"}
                </span>
              ))}
            </pre>
          )}
          {lines.length > limit && (
            <button type="button" onClick={() => setLimit(limit + DIFF_CHUNK)}>
              Show more lines
            </button>
          )}
          {incomplete && !narrow && (
            <button type="button" onClick={() => setNarrow(true)}>
              Load this file’s diff
            </button>
          )}
          {full.state === "loading" && <p role="status">Loading file diff…</p>}
          {full.state === "error" && (
            <button type="button" onClick={retry}>
              Retry file diff
            </button>
          )}
        </div>
      )}
    </details>
  );
}
