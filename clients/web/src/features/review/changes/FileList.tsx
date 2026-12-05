// A list of changed files with added and removed counts; each opens its diff in place. Each
// file's header and each change of an open diff is a row of the pane around the list, which
// the Vim keys move over (`file-keys.ts`).

import type { FileDiff } from "@agentcode/protocol";
import { useRef, useState } from "react";
import { Icon } from "../../../common";
import { rowAttrs } from "../../../common/hooks/keys";
import { DiffBody, FileHeader, LineCounts } from "../diff/DiffView";
import { FILE_ROW, useFileKeys } from "./file-keys";

export function FileList({
  files,
  label,
}: {
  readonly files: readonly FileDiff[];
  /** The list's accessible name. */
  readonly label: string;
}) {
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const toggle = (path: string) =>
    setOpen((s) => {
      const next = new Set(s);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  const root = useRef<HTMLUListElement>(null);
  useFileKeys(root, files, open, setOpen);
  let added = 0;
  let removed = 0;
  for (const f of files) {
    added += f.added;
    removed += f.removed;
  }

  return (
    <div className="flex flex-col gap-2">
      <p className="text-xs text-muted">
        {files.length === 1 ? "1 file" : `${files.length} files`} changed,{" "}
        <LineCounts added={added} removed={removed} />
      </p>
      <ul
        ref={root}
        aria-label={label}
        className="flex flex-col divide-y divide-line rounded-md border border-line"
      >
        {files.map((f) => {
          const isOpen = open.has(f.path);
          return (
            <li key={`${f.old_path ?? ""}>${f.path}`} className="flex flex-col">
              <button
                type="button"
                aria-expanded={isOpen}
                aria-label={`${f.path}: ${isOpen ? "hide" : "show"} diff`}
                onClick={() => toggle(f.path)}
                className="flex w-full items-center gap-2 px-3 py-2 hover:bg-raised"
                {...rowAttrs(`file:${f.path}`, { copy: f.path })}
                {...{ [FILE_ROW]: f.path }}
              >
                <Icon name={isOpen ? "chevronDown" : "chevronRight"} size={14} />
                <FileHeader file={f} />
              </button>
              {isOpen ? (
                <div className="px-3 pb-3">
                  <DiffBody file={f} rows />
                </div>
              ) : null}
            </li>
          );
        })}
      </ul>
    </div>
  );
}
