import { useEffect, useRef, useState } from "react";
import { Button, Dialog, IconButton, useApp, useStore } from "../../common";
import { ArchiveFlow, HookFlow, type Stage } from "./Flow";
import { type Draft, errors, type Hook, initial, isDraft, newHook } from "./model";
import { ExportDialog, ImportDialog } from "./Transfer";

function load(key: string): Draft {
  try {
    const value: unknown = JSON.parse(sessionStorage.getItem(key) ?? "null");
    if (isDraft(value)) return value;
  } catch {
    // A corrupt draft or unavailable storage must not prevent editing.
  }
  return initial;
}

export default function Editor() {
  const { servers } = useApp();
  const { currentId } = useStore(servers);
  const storageKey = `agentcode.web.workflows.v1.${currentId ?? "offline"}`;
  return <DraftEditor key={storageKey} storageKey={storageKey} />;
}

type Selection = "archive" | { index: number; stage: Stage } | null;

function DraftEditor({ storageKey }: { storageKey: string }) {
  const [draft, setDraft] = useState(() => load(storageKey));
  const [saved, setSaved] = useState(true);
  const [selected, setSelected] = useState<Selection>("archive");
  const [dialog, setDialog] = useState<"import" | "export" | number | null>(null);
  const added = useRef<number | null>(null);
  const list = useRef<HTMLDivElement>(null);
  const { hooks } = draft;
  const incomplete = hooks.findIndex((hook) => Object.values(errors(hook)).some(Boolean));

  useEffect(() => {
    if (added.current === null || added.current >= hooks.length) return;
    const row = list.current?.children[added.current];
    row?.querySelector<HTMLElement>("[aria-expanded=true]")?.focus({ preventScroll: true });
    row?.scrollIntoView?.({ block: "nearest" });
    added.current = null;
  }, [hooks.length]);

  const update = (next: Draft) => {
    setDraft(next);
    try {
      sessionStorage.setItem(storageKey, JSON.stringify(next));
      setSaved(true);
    } catch {
      setSaved(false);
    }
  };

  const append = (hook: Hook) => {
    added.current = hooks.length;
    setSelected({ index: hooks.length, stage: "trigger" });
    update({ ...draft, hooks: [...hooks, hook] });
  };

  return (
    <div className="@container mx-auto grid max-w-5xl grid-cols-1 gap-6 p-4 md:p-6">
      <header className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold">Workflows</h1>
          <p className="text-sm text-muted">
            This draft stays in this tab. Export TOML to apply it manually.
          </p>
        </div>
        <div className="flex flex-wrap gap-2">
          <Button onClick={() => setDialog("import")}>Import TOML</Button>
          <Button variant="primary" onClick={() => setDialog("export")} disabled={incomplete >= 0}>
            Export TOML
          </Button>
        </div>
        {!saved && (
          <p className="w-full text-sm text-warn" role="alert">
            Draft storage is unavailable. Export before leaving this page.
          </p>
        )}
        {incomplete >= 0 && (
          <p className="w-full text-xs text-warn" role="status">
            Complete hook {incomplete + 1} before exporting.
          </p>
        )}
      </header>

      <ArchiveFlow
        archive={draft.archive}
        change={(archive) => update({ ...draft, archive })}
        open={selected === "archive"}
        toggle={() => setSelected(selected === "archive" ? null : "archive")}
      />

      <section aria-label="Event hooks">
        <div className="flex items-center justify-between gap-2">
          <h2 className="text-sm font-semibold">Event hooks</h2>
          <Button size="sm" icon="plus" onClick={() => append(newHook())}>
            Add hook
          </Button>
        </div>
        <p className="mt-1 text-sm text-muted">
          Each hook runs a program independently when a matching event arrives.
        </p>
        <div className="mt-3 grid grid-cols-1 gap-5" ref={list}>
          {hooks.map((hook, index) => (
            <section
              // biome-ignore lint/suspicious/noArrayIndexKey: each controlled row represents a position in workflows.hooks.
              key={index}
              aria-label={`Hook ${index + 1}`}
            >
              <div className="mb-1 flex items-center gap-1">
                <h3 className="mr-auto text-xs font-medium text-muted">Hook {index + 1}</h3>
                <IconButton
                  size="sm"
                  icon="copy"
                  label={`Duplicate hook ${index + 1}`}
                  onClick={() => append(hook)}
                />
                <IconButton
                  size="sm"
                  icon="trash"
                  label={`Delete hook ${index + 1}`}
                  onClick={() => setDialog(index)}
                />
              </div>
              <HookFlow
                hook={hook}
                change={(next) => update({ ...draft, hooks: hooks.with(index, next) })}
                stage={
                  selected && selected !== "archive" && selected.index === index
                    ? selected.stage
                    : null
                }
                select={(stage) => setSelected(stage ? { index, stage } : null)}
              />
            </section>
          ))}
        </div>
      </section>

      {dialog === "import" && (
        <ImportDialog
          close={() => setDialog(null)}
          replace={(next) => {
            update(next);
            setDialog(null);
            setSelected(null);
          }}
        />
      )}
      {dialog === "export" && <ExportDialog draft={draft} close={() => setDialog(null)} />}
      {typeof dialog === "number" && (
        <Dialog
          open
          onClose={() => setDialog(null)}
          title={`Delete hook ${dialog + 1}?`}
          description="This removes the hook from your draft."
          footer={
            <>
              <Button data-autofocus onClick={() => setDialog(null)}>
                Cancel
              </Button>
              <Button
                variant="danger"
                onClick={() => {
                  update({ ...draft, hooks: hooks.filter((_, i) => i !== dialog) });
                  setDialog(null);
                  setSelected(null);
                }}
              >
                Delete hook
              </Button>
            </>
          }
        />
      )}
    </div>
  );
}
