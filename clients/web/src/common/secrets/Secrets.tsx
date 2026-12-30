import { useEffect, useRef, useState } from "react";
import { Button } from "../components/Button";
import { ControlRow } from "../components/ControlRow";
import { SelectField, TextField } from "../components/Field";
import { actionErrorMessage, useAction } from "../hooks/action";
import { useConnectionInfo, useServerView } from "../hooks/app";
import { QUESTIONS } from "../questions";
import { Revealed } from "../text/Revealed";

// CONTRACT: secrets/get and secrets/set only return metadata.
interface Metadata {
  revision: string;
  organizations: Record<string, string[]>;
  membership: Record<string, string>;
  projects: Record<string, string[]>;
  allow_entry: boolean;
}

type Target = { organization: string } | { project: string };
type Change =
  | { kind: "create" | "remove"; organization: string }
  | { kind: "assign"; project_id: string; organization: string }
  | { kind: "put"; target: Target; name: string; value: string }
  | { kind: "delete"; target: Target; name: string };

function metadata(value: unknown) {
  const result = value as Metadata;
  if (
    typeof result?.revision !== "string" ||
    !result.organizations ||
    !result.membership ||
    !result.projects
  ) {
    throw new Error("This server doesn’t support encrypted secrets.");
  }
  return result;
}

export function Secrets({ projectId }: { projectId?: string }) {
  const connection = useConnectionInfo();
  const [data, setData] = useState<Metadata | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [refresh, setRefresh] = useState(0);
  const [selected, setSelected] = useState("");
  const [saved, setSaved] = useState(false);
  const action = useAction();
  useEffect(() => {
    void refresh;
    setData(null);
    setSaved(false);
    setError(null);
    if (!connection?.scopes.includes("admin")) return;
    const controller = new AbortController();
    connection.client
      .callRaw("secrets/get", {}, { signal: controller.signal })
      .then(metadata)
      .then(
        (result) => {
          if (!controller.signal.aborted) setData(result);
        },
        (err: unknown) => {
          if (!controller.signal.aborted) setError(actionErrorMessage(err));
        },
      );
    return () => controller.abort();
  }, [connection, refresh]);
  const save = async (change: Change) => {
    if (!connection || !data?.allow_entry || action.busy) return;
    setSaved(false);
    await action.run(async () => {
      const next = metadata(
        await connection.client
          .callRaw("secrets/set", { revision: data.revision, change })
          .catch((err: unknown) => {
            // A failed RPC can echo request data. Never display a secret-bearing reply.
            if (change.kind === "put") {
              throw new Error(
                "Couldn’t save the secret. Check the service name and server keyring, then reload secrets and try again.",
              );
            }
            throw err;
          }),
      );
      if (change.kind === "create") setSelected(change.organization);
      setData(next);
      setSaved(true);
    });
  };
  const orgs = Object.keys(data?.organizations ?? {});
  const org = (orgs.includes(selected) ? selected : orgs[0]) ?? "";
  return (
    <section
      aria-label={projectId ? "Project secrets" : "Organization secrets"}
      className="flex flex-col gap-3 rounded-md border border-line p-4 text-sm"
    >
      <div className="flex items-center justify-between gap-2">
        <h2 className="font-semibold">{projectId ? "Project secrets" : "Organization secrets"}</h2>
        <ControlRow id="reload-secrets">
          <Button
            size="sm"
            variant="ghost"
            disabled={action.busy}
            onClick={() => {
              action.clear();
              setRefresh((n) => n + 1);
            }}
          >
            Reload secrets
          </Button>
        </ControlRow>
      </div>
      <p className="text-muted">
        Encrypted on this server with a key in its OS keyring. Values are write-only. The nono proxy
        uses them only for vault endpoints allowed in Project settings.
        {!projectId &&
          " A project can belong to one organization. Project secrets take precedence."}
      </p>
      {error ? (
        <p role="alert" className="text-danger">
          {error}
        </p>
      ) : !data ? (
        <p>Loading secrets…</p>
      ) : !data.allow_entry ? (
        <p>Use a local, SSH or TLS connection to manage secrets.</p>
      ) : (
        <fieldset className="flex min-w-0 flex-col gap-4" disabled={action.busy}>
          {projectId ? (
            <Project key={data.revision} data={data} project={projectId} save={save} />
          ) : (
            <>
              <NewOrganization key={data.revision} save={save} />
              {org && (
                <>
                  <ControlRow id="select-organization">
                    <SelectField
                      label="Organization"
                      value={org}
                      onChange={(e) => {
                        setSelected(e.currentTarget.value);
                        setSaved(false);
                        action.clear();
                      }}
                    >
                      {orgs.map((name) => (
                        <option key={name} value={name}>
                          {name}
                        </option>
                      ))}
                    </SelectField>
                  </ControlRow>
                  <Organization
                    key={org + data.revision}
                    organization={org}
                    data={data}
                    save={save}
                  />
                </>
              )}
            </>
          )}
        </fieldset>
      )}
      {action.error && (
        <p role="alert" className="text-danger">
          {action.error}
        </p>
      )}
      {saved && (
        <p role="status" className="text-ok">
          Saved. Running proxies keep their credentials until they stop.
        </p>
      )}
    </section>
  );
}

type Save = (change: Change) => Promise<void>;

function NewOrganization({ save }: { save: Save }) {
  const [name, setName] = useState("");
  return (
    <div className="flex flex-wrap items-end gap-2">
      <ControlRow id="organization-name" className="min-w-40 flex-1">
        <TextField
          label="New organization"
          placeholder="Organization name"
          value={name}
          onChange={(e) => setName(e.currentTarget.value)}
        />
      </ControlRow>
      <ControlRow id="create-organization">
        <Button
          disabled={!name.trim()}
          onClick={() => void save({ kind: "create", organization: name.trim() })}
        >
          Create organization
        </Button>
      </ControlRow>
    </div>
  );
}

interface ScopeProps {
  data: Metadata;
  save: Save;
}

function Organization({ organization, data, save }: ScopeProps & { organization: string }) {
  const projects = useServerView().projects;
  const [choice, setChoice] = useState("");
  const members = Object.keys(data.membership).filter((id) => data.membership[id] === organization);
  const names = data.organizations[organization] ?? [];
  return (
    <>
      <h3 className="font-medium">Member projects</h3>
      {members.map((id) => {
        const project = projects.find((p) => p.id === id);
        return (
          <div key={id} className="flex flex-wrap items-center justify-between gap-2">
            <Revealed exact breaks text={project?.root ?? id} />
            <ControlRow id={`leave:${id}`}>
              <Button
                size="sm"
                onClick={() => void save({ kind: "assign", project_id: id, organization: "" })}
              >
                Remove from organization
              </Button>
            </ControlRow>
          </div>
        );
      })}
      <div className="flex flex-wrap items-end gap-2">
        <ControlRow id="member" className="min-w-40 flex-1">
          <SelectField
            label="Add a project"
            value={choice}
            onChange={(e) => setChoice(e.currentTarget.value)}
          >
            <option value="">Choose an unassigned checkout</option>
            {projects
              .filter((p) => p.id !== QUESTIONS && !p.machine_id && !data.membership[p.id])
              .map((p) => (
                <option value={p.id} key={p.id}>
                  {p.root}
                </option>
              ))}
          </SelectField>
        </ControlRow>
        <ControlRow id="join">
          <Button
            disabled={!choice}
            onClick={() => void save({ kind: "assign", project_id: choice, organization })}
          >
            Add to organization
          </Button>
        </ControlRow>
      </div>
      <Entries names={names} target={{ organization }} save={save} />
      {!members.length && !names.length && (
        <ControlRow id="remove-organization">
          <Button size="sm" onClick={() => void save({ kind: "remove", organization })}>
            Remove empty organization
          </Button>
        </ControlRow>
      )}
    </>
  );
}

function Project({ project, data, save }: ScopeProps & { project: string }) {
  const org = data.membership[project] ?? "";
  const [choice, setChoice] = useState(org);
  const names = data.projects[project] ?? [];
  const inherited = (data.organizations[org] ?? []).filter((name) => !names.includes(name));
  return (
    <>
      <div className="flex flex-wrap items-end gap-2">
        <ControlRow id="membership" className="min-w-40 flex-1">
          <SelectField
            label="Organization"
            value={choice}
            onChange={(e) => setChoice(e.currentTarget.value)}
          >
            <option value="">None</option>
            {Object.keys(data.organizations).map((o) => (
              <option key={o} value={o}>
                {o}
              </option>
            ))}
          </SelectField>
        </ControlRow>
        <ControlRow id="assign">
          <Button
            disabled={org === choice}
            onClick={() => void save({ kind: "assign", project_id: project, organization: choice })}
          >
            Save membership
          </Button>
        </ControlRow>
      </div>
      <p className="text-muted">
        Project secrets override organization secrets with the same service name.
        {org && ` Inherited from ${org} · ${inherited.join(", ") || "none"}`}
      </p>
      <Entries target={{ project }} names={names} save={save} />
    </>
  );
}

function Entries({ target, names, save }: { target: Target; names: string[]; save: Save }) {
  const [name, setName] = useState("");
  const [remove, setRemove] = useState("");
  const input = useRef<HTMLInputElement>(null);
  const put = () => {
    if (!input.current) return;
    const value = input.current.value;
    input.current.value = "";
    void save({ kind: "put", target, name: name.trim(), value });
  };
  return (
    <>
      <h3 className="border-t border-line pt-3 font-medium">Stored services</h3>
      {names.length === 0 && <p className="text-muted">No secrets saved here.</p>}
      {names.map((service) => (
        <div key={service} className="flex flex-wrap items-center gap-2">
          <code className="min-w-0 flex-1 break-all">{service}</code>
          <ControlRow id={`rotate:${service}`}>
            <Button
              size="sm"
              onClick={() => {
                setName(service);
                input.current?.focus();
              }}
            >
              Replace
            </Button>
          </ControlRow>
          {remove === service ? (
            <>
              <ControlRow id="cancel">
                <Button size="sm" onClick={() => setRemove("")}>
                  Cancel
                </Button>
              </ControlRow>
              <ControlRow id="confirm">
                <Button
                  size="sm"
                  variant="danger"
                  onClick={() => void save({ kind: "delete", target, name: service })}
                >
                  Confirm deletion
                </Button>
              </ControlRow>
            </>
          ) : (
            <ControlRow id={`delete:${service}`}>
              <Button size="sm" onClick={() => setRemove(service)}>
                Delete
              </Button>
            </ControlRow>
          )}
        </div>
      ))}
      {remove && (
        <p className="text-warn">
          Deleting a secret can interrupt new launches. Removing a project override restores the
          organization value if available.
        </p>
      )}
      <div className="flex flex-wrap items-end gap-2">
        <ControlRow id="service" className="min-w-36 flex-1">
          <TextField
            label="Service name"
            autoComplete="off"
            spellCheck={false}
            placeholder="openai"
            value={name}
            onChange={(e) => setName(e.currentTarget.value)}
          />
        </ControlRow>
        <ControlRow id="value" className="min-w-36 flex-1">
          <TextField label="Secret value" type="password" autoComplete="new-password" ref={input} />
        </ControlRow>
        <ControlRow id="save-secret">
          <Button variant="primary" disabled={!name.trim()} onClick={put}>
            {names.includes(name.trim()) ? "Replace secret" : "Save secret"}
          </Button>
        </ControlRow>
      </div>
      <p className="text-xs text-muted">
        Use openai, anthropic or a custom service from the server user’s nono profile. Only give
        access to operations that won’t return the secret.
      </p>
    </>
  );
}

export function SecretsPage() {
  const connection = useConnectionInfo();
  return connection && <Secrets key={connection.server.server.id} />;
}
