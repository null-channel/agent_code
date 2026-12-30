import { projectMachine } from "@agentcode/client";
import type { Project } from "@agentcode/protocol";
import { useEffect, useState } from "react";
import { Button } from "../../common/components/Button";
import { ControlRow } from "../../common/components/ControlRow";
import { SelectField, TextAreaField } from "../../common/components/Field";
import { Link } from "../../common/components/Link";
import { actionErrorMessage, useAction } from "../../common/hooks/action";
import { useConnectionInfo } from "../../common/hooks/app";
import { Secrets } from "../../common/secrets/Secrets";
import type { ConnectionInfo } from "../../extensions/types";

// CONTRACT: local admin methods until project/sandbox/{get,set} are generated.
interface Snapshot {
  revision: string;
  profiles: string[];
  builtin_default: boolean;
  active: string | null;
  saved: string | null;
  restart_required: boolean;
  vault_endpoints: string[];
}

function snapshot(value: unknown): Snapshot {
  const data = value as Snapshot;
  if (
    typeof data?.revision !== "string" ||
    !Array.isArray(data.profiles) ||
    !Array.isArray(data.vault_endpoints) ||
    typeof data.restart_required !== "boolean" ||
    !(data.active === null || typeof data.active === "string") ||
    !(data.saved === null || typeof data.saved === "string")
  ) {
    throw new Error("This server doesn’t support sandbox settings.");
  }
  return data;
}

export function ProjectSandbox({ project }: { project: Project }) {
  const connection = useConnectionInfo();
  return (
    <section aria-label="Sandbox" className="flex flex-col gap-3 text-sm">
      <h2 className="font-semibold">Sandbox</h2>
      {projectMachine(project) !== null ? (
        <p className="text-muted">
          Connect directly to this checkout’s server to manage its nono sandbox and secrets.
        </p>
      ) : !connection?.scopes.includes("admin") ? (
        <p className="text-muted">
          Admin access is required to manage the nono sandbox and secrets.
        </p>
      ) : (
        <Editor
          key={`${connection.server.server.id}:${project.id}`}
          connection={connection}
          id={project.id}
        />
      )}
    </section>
  );
}

function Editor({ connection, id }: { connection: ConnectionInfo; id: string }) {
  const [data, setData] = useState<Snapshot | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [refresh, setRefresh] = useState(0);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    const controller = new AbortController();
    setData(null);
    setError(null);
    void refresh;
    connection.client
      .callRaw("project/sandbox/get", { project_id: id }, { signal: controller.signal })
      .then(snapshot)
      .then(
        (result) => {
          if (!controller.signal.aborted) setData(result);
        },
        (err: unknown) => {
          if (!controller.signal.aborted) setError(actionErrorMessage(err));
        },
      );
    return () => controller.abort();
  }, [connection, id, refresh]);
  const reload = () => setRefresh((n) => n + 1);
  return (
    <>
      {error ? (
        <p className="text-muted">{error}</p>
      ) : data === null ? (
        <p>Loading nono settings…</p>
      ) : (
        <Policy
          key={data.revision}
          connection={connection}
          id={id}
          data={data}
          saved={setData}
          reload={reload}
        />
      )}
      {error ? (
        <ControlRow id={`${id}:retry`}>
          <Button onClick={reload}>Retry</Button>
        </ControlRow>
      ) : null}
      <div className="flex flex-wrap items-center gap-3">
        <ControlRow id={`${id}:secrets`}>
          <Button aria-expanded={open} onClick={() => setOpen(!open)}>
            {open ? "Hide project secrets" : "Manage project secrets"}
          </Button>
        </ControlRow>
        <ControlRow id={`${id}:orgs`}>
          <Link to="/settings/secrets" className="text-accent hover:underline">
            Organization secrets
          </Link>
        </ControlRow>
      </div>
      {open && <Secrets projectId={id} />}
    </>
  );
}

function Policy({
  connection,
  id,
  data,
  saved,
  reload,
}: {
  connection: ConnectionInfo;
  id: string;
  data: Snapshot;
  saved: (value: Snapshot) => void;
  reload: () => void;
}) {
  const [profile, setProfile] = useState(
    data.saved ?? (data.profiles.includes("default") ? "default" : ""),
  );
  const [rules, setRules] = useState(data.vault_endpoints.join("\n"));
  const action = useAction();
  const endpoints = rules
    .split("\n")
    .map((s) => s.trim())
    .filter(Boolean);
  const disable = !profile && data.saved !== null;
  const changed =
    profile !== data.saved || endpoints.join("\n") !== data.vault_endpoints.join("\n");
  const save = () => {
    const change = disable ? "disable" : { profile: { name: profile, vault_endpoints: endpoints } };
    void action.run(async () => {
      saved(
        snapshot(
          await connection.client.callRaw("project/sandbox/set", {
            project_id: id,
            revision: data.revision,
            change,
          }),
        ),
      );
    });
  };
  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p>
          Active now · <strong>{data.active === null ? "Off" : `nono · ${data.active}`}</strong>
        </p>
        <ControlRow id={`${id}:reload`}>
          <Button size="sm" variant="ghost" disabled={action.busy} onClick={reload}>
            Reload profiles
          </Button>
        </ControlRow>
      </div>
      {data.restart_required && (
        <p role="status" className="rounded-md border border-line bg-raised p-3 text-warn">
          Saved for next restart · {data.saved ?? "Off"}. Finish active turns, restart the agentcode
          server, then start a new session.
        </p>
      )}
      <ControlRow id={`${id}:profile`}>
        <SelectField
          label="nono profile"
          disabled={action.busy}
          value={profile}
          hint={
            <>
              Profiles come from the server user’s{" "}
              <code className="break-all">~/.config/nono/profiles/</code> directory.
            </>
          }
          onChange={(e) => setProfile(e.currentTarget.value)}
        >
          {data.saved !== null ? (
            <option value="">Off</option>
          ) : (
            <option value="" disabled>
              Choose a profile
            </option>
          )}
          {data.saved && !data.profiles.includes(data.saved) && (
            <option disabled value={data.saved}>
              {data.saved} (unavailable)
            </option>
          )}
          {data.profiles.map((name) => (
            <option value={name} key={name}>
              {name}
            </option>
          ))}
        </SelectField>
      </ControlRow>
      {profile === "default" && data.builtin_default && (
        <p className="text-muted">
          The built-in default grants no workspace access and leaves network access unrestricted.
          Choose a custom profile to grant workspace access.
        </p>
      )}
      {disable ? (
        <p className="text-warn">
          Disabling removes this checkout’s policy, including its agent list and proxy rules.
          Encrypted secrets and saved grants remain.
        </p>
      ) : (
        <ControlRow id={`${id}:endpoints`}>
          <TextAreaField
            label="Vault proxy endpoints (optional)"
            rows={2}
            value={rules}
            placeholder="openai:POST:/v1/responses"
            spellCheck={false}
            disabled={action.busy}
            onChange={(e) => setRules(e.currentTarget.value)}
            hint="One service:METHOD:/path per line. Each service needs a project or organization secret. Any process in this sandbox can use the allowed operations. Never enter a key here."
          />
        </ControlRow>
      )}
      <div className="flex flex-wrap items-center gap-3">
        <ControlRow id={`${id}:save-sandbox`}>
          <Button
            variant={disable ? "danger" : "primary"}
            disabled={action.busy || !changed || (!disable && !profile)}
            onClick={save}
          >
            {action.busy
              ? "Saving…"
              : disable
                ? "Disable sandbox"
                : data.saved === null
                  ? "Enable sandbox"
                  : "Save sandbox"}
          </Button>
        </ControlRow>
        <span className="text-xs text-muted">
          Applies to agent processes after a server restart.
        </span>
      </div>
      {action.error && (
        <p role="alert" className="text-danger">
          {action.error}
        </p>
      )}
    </>
  );
}
