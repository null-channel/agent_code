import { type ReactNode, useState } from "react";
import { Button, Dialog, hasScope, Icon, IconButton, useServerView } from "../../../common";
import { activateAttrs } from "../../../common/hooks/keys";
import type { ConnectionInfo, SettingsPageProps } from "../../../extensions/types";
import { SettingRow, useSettingRows } from "../settings/rows";
import { connectionKey, useLoad } from "../shared/load";
import { ErrorLine, LoadState, Muted } from "../shared/ui";
import { AgentEditor } from "./AgentEditor";
import { CloudProviderSettings } from "./CloudProviderSettings";
import { type ModelAgent, type ModelChange, modelSettings, newAgent, type Provider } from "./model";
import { ProviderEditor } from "./ProviderEditor";

type Edit =
  | { kind: "provider"; provider: Provider | null }
  | { kind: "agent"; agent: ModelAgent; editing: boolean }
  | { kind: "remove"; target: "server" | "agent"; id: string; label: string };

export function ModelServersPage({ connection }: SettingsPageProps) {
  useSettingRows();
  const [generation, setGeneration] = useState(0);
  if (connection === null || !hasScope(connection.scopes, "admin")) return null;
  return (
    <Page
      key={`${connectionKey(connection)}|${generation}`}
      connection={connection}
      refresh={() => setGeneration((old) => old + 1)}
    />
  );
}

function Page({ connection, refresh }: { connection: ConnectionInfo; refresh: () => void }) {
  const [loaded, , setLoaded] = useLoad(connectionKey(connection), () =>
    modelSettings(connection.client),
  );
  const [edit, setEdit] = useState<Edit | null>(null);
  const [error, setError] = useState<unknown>(null);
  const [saving, setSaving] = useState(false);
  const [status, setStatus] = useState("");
  const picker = useServerView().agents.find(
    (a) => a.origin === "built_in" && a.config.some((o) => o.key === "model" && o.kind === "text"),
  );

  function open(next: Edit | null) {
    setError(null);
    setEdit(next);
    if (next !== null) setStatus("");
  }

  if (loaded.state !== "ok") {
    return (
      <div className="flex flex-col items-start gap-2">
        <LoadState loaded={loaded} what="model servers" />
        {loaded.state === "error" && (
          <SettingRow inline id="retry-model-settings">
            <Button {...activateAttrs} size="sm" icon="refresh" onClick={refresh}>
              Retry
            </Button>
          </SettingRow>
        )}
      </div>
    );
  }
  const { revision, providers, agents, reserved_ids, tools, mcp_servers, cloud, allow_key_entry } =
    loaded.value;
  const agentIds = [...reserved_ids, ...agents.map((agent) => agent.id)];

  async function save(change: ModelChange, success: string) {
    if (saving) return;
    setSaving(true);
    setError(null);
    try {
      setLoaded(await modelSettings(connection.client, { revision, change }));
      setStatus(success);
      open(null);
    } catch (error) {
      setError(
        change.method === "setCloud" && change.api_key !== undefined
          ? new Error(
              "Unable to save the API key. Check the key and server connection, then try again.",
            )
          : error,
      );
    } finally {
      setSaving(false);
    }
  }

  function addAgent() {
    const first = providers[0];
    if (first === undefined) return;
    open({
      kind: "agent",
      agent: newAgent(first.id),
      editing: false,
    });
  }

  return (
    <div className="flex max-w-4xl flex-col gap-6 text-sm">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="text-muted">
          Manage local, LAN and cloud models for{" "}
          <strong className="font-medium text-fg">{connection.server.server.name}</strong>.
        </p>
        <SettingRow inline id="reload-model-settings">
          <IconButton
            {...activateAttrs}
            size="sm"
            icon="refresh"
            label="Reload model settings"
            onClick={refresh}
          />
        </SettingRow>
      </div>
      {status && (
        <p role="status" className="text-sm text-accent">
          {status}
        </p>
      )}

      <p className="text-muted">
        After saving a model server or connecting a cloud provider, select Nullius and choose a
        model in the prompt picker.
      </p>
      {edit === null && error !== null && <ErrorLine error={error} />}
      {picker?.probe?.message &&
        (providers.length > 0 || cloud?.some((p) => p.configured.length > 0)) && (
          <p role="status" className="text-sm text-warn">
            {picker.probe.message}
          </p>
        )}
      {cloud?.map((provider) => (
        <CloudProviderSettings
          key={provider.kind}
          provider={provider}
          models={picker?.models}
          allowKeyEntry={allow_key_entry === true}
          saving={saving}
          save={save}
        />
      ))}

      <section aria-labelledby="model-endpoints-title" className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 id="model-endpoints-title" className="font-semibold">
            Local and LAN servers
          </h3>
          <SettingRow inline id="add-model-server">
            <Button
              {...activateAttrs}
              icon="plus"
              variant="primary"
              size="sm"
              onClick={() => open({ kind: "provider", provider: null })}
            >
              Add model server
            </Button>
          </SettingRow>
        </div>
        {providers.length === 0 ? (
          <EmptyState>
            No endpoints configured. Add an OpenAI-compatible server on this machine or your LAN.
          </EmptyState>
        ) : (
          <ul className="flex flex-col gap-2">
            {providers.map((provider) => {
              const dependent = agents.filter((agent) => agent.provider === provider.id);
              return (
                <li
                  key={provider.id}
                  aria-label={provider.id}
                  className="flex flex-wrap items-center gap-3 rounded-lg border border-line p-3"
                >
                  <div className="mr-auto min-w-0">
                    <div className="flex flex-wrap items-center gap-2">
                      <h4 className="font-semibold break-all">{provider.id}</h4>
                      {provider.readonly && (
                        <span className="text-xs text-muted">File-managed</span>
                      )}
                    </div>
                    <p className="mt-0.5 font-mono text-xs break-all text-muted">
                      {provider.base_url}
                    </p>
                    {dependent.length > 0 && (
                      <p className="mt-1 text-xs text-muted">
                        Used by {dependent.map((agent) => agent.name).join(", ")}
                      </p>
                    )}
                  </div>
                  <div className="flex flex-wrap gap-1.5">
                    <SettingRow inline id={`edit-model-server:${provider.id}`}>
                      <Button
                        {...activateAttrs}
                        size="sm"
                        icon={provider.readonly ? "execute" : "edit"}
                        onClick={() => open({ kind: "provider", provider })}
                      >
                        {provider.readonly ? "View and test" : "Edit server"}
                      </Button>
                    </SettingRow>
                    {!provider.readonly && dependent.length === 0 && (
                      <SettingRow inline id={`remove-model-server:${provider.id}`}>
                        <IconButton
                          {...activateAttrs}
                          size="sm"
                          icon="trash"
                          label={`Remove server ${provider.id}`}
                          onClick={() =>
                            open({
                              kind: "remove",
                              target: "server",
                              id: provider.id,
                              label: provider.id,
                            })
                          }
                        />
                      </SettingRow>
                    )}
                  </div>
                </li>
              );
            })}
          </ul>
        )}
      </section>

      <section aria-labelledby="model-agents-title" className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h3 id="model-agents-title" className="mr-auto font-semibold">
            Custom agents
          </h3>
          {providers.length > 0 && (
            <SettingRow inline id="add-model-agent">
              <Button {...activateAttrs} icon="plus" size="sm" onClick={addAgent}>
                Add custom agent
              </Button>
            </SettingRow>
          )}
        </div>
        <p className="text-muted">
          Optionally save a default model, instructions and tools for a specific server.
        </p>
        {agents.length === 0 ? (
          <EmptyState>No custom agents configured.</EmptyState>
        ) : (
          <ul className="flex flex-col gap-2">
            {agents.map((agent) => (
              <li
                key={agent.id}
                aria-label={agent.name}
                className="flex flex-wrap items-center gap-3 rounded-lg border border-line p-3"
              >
                <div className="mr-auto min-w-0">
                  <div className="flex flex-wrap items-center gap-2">
                    <h4 className="font-semibold break-all">{agent.name}</h4>
                    <code className="text-xs break-all text-muted">{agent.id}</code>
                  </div>
                  <p className="mt-0.5 flex flex-wrap items-center gap-x-1.5 font-mono text-xs break-all text-muted">
                    <span>{agent.provider}</span>
                    <Icon name="chevronRight" size={13} />
                    <span>{agent.model}</span>
                  </p>
                </div>
                <div className="flex flex-wrap gap-1.5">
                  <SettingRow inline id={`edit-model-agent:${agent.id}`}>
                    <Button
                      {...activateAttrs}
                      size="sm"
                      icon="edit"
                      onClick={() => open({ kind: "agent", agent, editing: true })}
                    >
                      Edit agent
                    </Button>
                  </SettingRow>
                  <SettingRow inline id={`remove-model-agent:${agent.id}`}>
                    <IconButton
                      {...activateAttrs}
                      size="sm"
                      icon="trash"
                      label={`Remove agent ${agent.name}`}
                      onClick={() =>
                        open({ kind: "remove", target: "agent", id: agent.id, label: agent.name })
                      }
                    />
                  </SettingRow>
                </div>
              </li>
            ))}
          </ul>
        )}
      </section>

      {edit?.kind === "provider" && (
        <ProviderEditor
          client={connection.client}
          provider={edit.provider}
          existingIds={[
            ...providers.map((p) => p.id),
            ...(cloud?.flatMap((entry) => entry.configured) ?? []),
          ]}
          saving={saving}
          error={error}
          onClose={() => open(null)}
          onSave={(provider) =>
            void save({ method: "setProvider", provider }, `Saved server ${provider.id}.`)
          }
        />
      )}
      {edit?.kind === "agent" && (
        <AgentEditor
          client={connection.client}
          initial={edit.agent}
          providers={providers}
          unavailableIds={agentIds}
          toolCatalog={{ tools, mcpServers: mcp_servers }}
          editing={edit.editing}
          saving={saving}
          error={error}
          onClose={() => open(null)}
          onSave={(agent) => void save({ method: "setAgent", agent }, `Saved agent ${agent.name}.`)}
        />
      )}
      {edit?.kind === "remove" && (
        <Dialog
          open
          title={`Remove ${edit.target}`}
          onClose={() => {
            if (!saving) open(null);
          }}
          footer={
            <>
              <Button data-autofocus onClick={() => open(null)} disabled={saving}>
                Cancel
              </Button>
              <Button
                variant="danger"
                disabled={saving}
                onClick={() =>
                  void save(
                    {
                      method: edit.target === "server" ? "removeProvider" : "removeAgent",
                      id: edit.id,
                    },
                    `Removed configuration for ${edit.label}.`,
                  )
                }
              >
                {saving ? "Removing…" : "Remove"}
              </Button>
            </>
          }
        >
          <Muted>
            Remove the saved {edit.target} configuration for {edit.label}?
          </Muted>
          {error !== null && <ErrorLine error={error} />}
        </Dialog>
      )}
    </div>
  );
}

function EmptyState({ children }: { children: ReactNode }) {
  return (
    <p className="rounded-lg border border-dashed border-line px-4 py-5 text-muted">{children}</p>
  );
}
