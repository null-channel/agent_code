import { useState } from "react";
import { Button, buttonClass, Dialog, ExactText, TextAreaField } from "../../common";
import { type Draft, exportToml, importToml } from "./model";

export function ImportDialog({
  replace,
  close,
}: {
  replace: (draft: Draft) => void;
  close: () => void;
}) {
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [reading, setReading] = useState(false);
  const readFile = async (file: File) => {
    setReading(true);
    setError(null);
    try {
      // A full config can contain credentials. Show only the workflow tables.
      setText(exportToml(importToml(await file.text())));
    } catch {
      setError(
        "Could not load workflows from that file. Paste the workflow sections to check them.",
      );
    } finally {
      setReading(false);
    }
  };
  const load = () => {
    try {
      replace(importToml(text));
    } catch (e) {
      setError(e instanceof Error ? e.message : "Could not read the workflow settings.");
    }
  };
  return (
    <Dialog
      open
      onClose={close}
      title="Import workflows"
      wide
      description="Choose a local TOML file or paste the workflow sections. Importing replaces this draft. Other settings and comments are ignored."
      footer={
        <>
          <Button onClick={close}>Cancel</Button>
          <Button variant="primary" disabled={reading || !text.trim()} onClick={load}>
            Replace draft
          </Button>
        </>
      }
    >
      <input
        type="file"
        accept=".toml"
        aria-label="Choose TOML file"
        disabled={reading}
        className="mb-4 w-full text-sm text-muted file:mr-3 file:cursor-pointer file:rounded-md file:border file:border-line file:bg-raised file:px-3 file:py-1.5 file:text-fg"
        onChange={(e) => {
          const file = e.currentTarget.files?.[0];
          e.currentTarget.value = "";
          if (file) void readFile(file);
        }}
      />
      <TextAreaField
        label="Workflow TOML"
        className="font-mono"
        rows={12}
        disabled={reading}
        value={text}
        spellCheck={false}
        placeholder={'[workflows]\narchive_after_push = "commit_and_push"'}
        error={error}
        onChange={(e) => {
          setText(e.target.value);
          setError(null);
        }}
      />
    </Dialog>
  );
}

export function ExportDialog({ draft, close }: { draft: Draft; close: () => void }) {
  const [status, setStatus] = useState("");
  let text: string;
  try {
    text = exportToml(draft);
  } catch (error) {
    return (
      <Dialog open onClose={close} title="Export workflows">
        <p role="alert">
          {error instanceof Error ? error.message : "Could not export this draft."}
        </p>
      </Dialog>
    );
  }
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      setStatus("Copied");
    } catch {
      setStatus("Clipboard unavailable. Select the TOML or download the file.");
    }
  };
  return (
    <Dialog
      open
      onClose={close}
      title="Export workflows"
      wide
      footer={
        <>
          <span className="mr-auto self-center text-xs text-muted" role="status">
            {status}
          </span>
          <a
            className={buttonClass()}
            download="workflows.toml"
            href={`data:text/plain;charset=utf-8,${encodeURIComponent(text)}`}
          >
            Download
          </a>
          <Button variant="primary" icon="copy" onClick={copy}>
            Copy TOML
          </Button>
        </>
      }
    >
      <div className="grid gap-3 text-sm">
        <p>
          Replace only the workflow sections in the server user’s{" "}
          <code className="break-all">$XDG_CONFIG_HOME/agentcode/config.toml</code> (default{" "}
          <code className="break-all">~/.config/agentcode/config.toml</code>), then restart the
          server.
        </p>
        <p className="text-xs text-warn">
          Review each command first. Hooks run with the server user’s privileges across all projects
          on that computer.
        </p>
        <ExactText label="Workflow TOML" text={text} maxHeight="max-h-[45dvh]" />
      </div>
    </Dialog>
  );
}
