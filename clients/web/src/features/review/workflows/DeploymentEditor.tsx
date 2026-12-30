import type { Project } from "@agentcode/protocol";
import { useId, useState } from "react";
import { Button, Dialog, SelectField, TextField } from "../../../common";
import type { Metadata } from "../../../common/secrets/Secrets";
import type { ConnectionInfo } from "../../../extensions/types";
import { connectionKey, useLoad } from "../shared/load";
import type { Hook } from "./model";

interface Props {
  initial: Hook;
  projects: readonly Project[];
  busy: boolean;
  error: string | null;
  close: () => void;
  connection: ConnectionInfo;
  onSave: (hook: Hook) => void;
}

export function DeploymentEditor({
  initial,
  projects,
  busy,
  error,
  close,
  connection,
  onSave,
}: Props) {
  const form = useId();
  const [name, setName] = useState(initial.name);
  const [project, setProject] = useState(initial.project_id ?? "");
  const [seconds, setSeconds] = useState(String(initial.timeout_secs));
  const [push, setPush] = useState(initial.deployment?.push);
  const [ssh, setSsh] = useState(initial.deployment?.ssh);
  const [loaded] = useLoad(
    connectionKey(connection),
    async () => (await connection.client.callRaw("secrets/get", {})) as Metadata,
  );
  const vault = loaded.state === "ok" ? loaded.value : null;
  const org = vault?.membership[project] ?? "";
  const names = new Set([
    ...(vault?.projects[project] ?? []),
    ...(vault?.organizations[org] ?? []),
  ]);
  const options = (prefix: string) =>
    [...names]
      .filter((n) => n.startsWith(prefix))
      .map((n) => (
        <option value={n.slice(prefix.length)} key={n}>
          {n}
        </option>
      ));
  const valid =
    !!project &&
    !!(push || ssh) &&
    (!push || names.has(`docr:${push.secret}`)) &&
    (!ssh || names.has(`ssh:${ssh.secret}`));
  return (
    <Dialog
      open
      wide
      title="Deploy"
      onClose={() => {
        if (!busy) close();
      }}
      footer={
        <>
          <Button disabled={busy} onClick={close}>
            Cancel
          </Button>
          <Button variant="primary" form={form} type="submit" disabled={busy || !valid}>
            Save workflow
          </Button>
        </>
      }
    >
      <form
        id={form}
        onSubmit={(e) => {
          e.preventDefault();
          if (valid)
            onSave({
              ...initial,
              name,
              project_id: project,
              timeout_secs: Number(seconds),
              deployment: { ...(push && { push }), ...(ssh && { ssh }) },
            });
        }}
      >
        <fieldset disabled={busy} className="grid gap-4 text-sm">
          <p>
            Run manually on a trusted project with an active sandbox. Each step uses the server’s
            vault. No checkout scripts run here.
          </p>
          <TextField label="Workflow name" value={name} onChange={(e) => setName(e.target.value)} />
          <SelectField
            label="Project"
            required
            value={project}
            onChange={(e) => {
              setProject(e.target.value);
              if (push) setPush({ ...push, secret: "" });
              if (ssh) setSsh({ ...ssh, secret: "" });
            }}
          >
            <option value="">Choose a project</option>
            {projects.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name} · {p.root}
              </option>
            ))}
          </SelectField>
          <p className="text-xs text-muted">
            Add deployment secrets in Project settings → Sandbox or Settings → Secrets. Keep the
            agent away from the Docker socket and server keyring.
          </p>
          {loaded.state === "error" && <p role="alert">Couldn’t load secret names.</p>}
          <label>
            <input
              type="checkbox"
              checked={!!push}
              onChange={(e) => setPush(e.target.checked ? { secret: "", image: "" } : undefined)}
            />{" "}
            Push to DigitalOcean Container Registry
          </label>
          {push && (
            <>
              <SelectField
                label="Registry token"
                required
                value={push.secret}
                onChange={(e) => setPush({ ...push, secret: e.target.value })}
              >
                <option value="">Choose a registry secret</option>
                {options("docr:")}
              </SelectField>
              <TextField
                label="Local Docker image with tag"
                required
                placeholder="registry.digitalocean.com/team/app:v1"
                value={push.image}
                onChange={(e) => setPush({ ...push, image: e.target.value })}
              />
            </>
          )}
          <label>
            <input
              type="checkbox"
              checked={!!ssh}
              onChange={(e) =>
                setSsh(
                  e.target.checked
                    ? { secret: "", user: "", host: "", port: 22, script: "" }
                    : undefined,
                )
              }
            />{" "}
            Run a remote script over SSH
          </label>
          {ssh && (
            <>
              <SelectField
                label="Deploy key"
                required
                value={ssh.secret}
                onChange={(e) => setSsh({ ...ssh, secret: e.target.value })}
              >
                <option value="">Choose an SSH key</option>
                {options("ssh:")}
              </SelectField>
              <div className="grid gap-2 sm:grid-cols-3">
                <TextField
                  label="SSH user"
                  required
                  value={ssh.user}
                  onChange={(e) => setSsh({ ...ssh, user: e.target.value })}
                />
                <TextField
                  label="Host in known_hosts"
                  required
                  value={ssh.host}
                  onChange={(e) => setSsh({ ...ssh, host: e.target.value })}
                />
                <TextField
                  label="Port"
                  required
                  type="number"
                  min={1}
                  max={65535}
                  value={ssh.port || ""}
                  onChange={(e) => setSsh({ ...ssh, port: Number(e.target.value) })}
                />
              </div>
              <TextField
                label="Remote script path"
                required
                placeholder="/usr/local/bin/deploy"
                value={ssh.script}
                onChange={(e) => setSsh({ ...ssh, script: e.target.value })}
                hint="Absolute path without arguments. SSH runs only after a successful push if both steps are enabled."
              />
            </>
          )}
          <TextField
            label="Timeout per step (seconds)"
            type="number"
            min={1}
            max={3600}
            required
            value={seconds}
            onChange={(e) => setSeconds(e.target.value)}
          />
          {error && (
            <p role="alert" className="text-danger">
              {error}
            </p>
          )}
        </fieldset>
      </form>
    </Dialog>
  );
}
