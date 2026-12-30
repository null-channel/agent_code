import type { ModelInfo } from "@agentcode/protocol";
import { useState } from "react";
import { Button, Link, TextField } from "../../../common";
import { SettingRow } from "../settings/rows";
import type { CloudKind, CloudProvider, ModelChange } from "./model";

const labels: Record<CloudKind, { name: string; models: string; environment: string }> = {
  openai: { name: "OpenAI", models: "GPT and Codex", environment: "OPENAI_API_KEY" },
  anthropic: { name: "Anthropic", models: "Claude", environment: "ANTHROPIC_API_KEY" },
};

export function CloudProviderSettings({
  provider,
  models: listed,
  allowKeyEntry,
  saving,
  save,
}: {
  provider: CloudProvider;
  models: readonly ModelInfo[] | undefined;
  allowKeyEntry: boolean;
  saving: boolean;
  save: (change: ModelChange, success: string) => Promise<void>;
}) {
  const [key, setKey] = useState("");
  const { kind, configured, managed, key_available } = provider;
  const { name, models, environment } = labels[kind];
  const titleId = `model-cloud-${kind}`;
  const canEdit = configured.length === 0 || managed !== null;
  const canUseEnvironment = managed === null && key_available;

  return (
    <section
      aria-labelledby={titleId}
      className="flex flex-col gap-3 rounded-lg border border-line p-4"
    >
      <div>
        <h3 id={titleId} className="font-semibold">
          {name}
        </h3>
        <p className="text-muted">{models} models in Nullius.</p>
      </div>
      {configured.length > 0 && (
        <ul className="flex flex-col gap-2">
          {configured.map((id) => (
            <li key={id} className="flex items-center gap-2">
              <span className="font-medium">{id}</span>
              {listed && (
                <span className="text-xs text-muted">
                  {listed.filter((model) => model.id.startsWith(`${id}/`)).length} listed
                </span>
              )}
              {id === managed ? (
                <SettingRow inline id={`disconnect-model-cloud:${kind}`}>
                  <Button
                    type="button"
                    size="sm"
                    disabled={saving}
                    onClick={() => {
                      setKey("");
                      void save(
                        { method: "setCloud", kind, enabled: false },
                        `Disconnected ${name}.`,
                      );
                    }}
                  >
                    Disconnect {name}
                  </Button>
                </SettingRow>
              ) : (
                <span className="text-xs text-muted">File-managed</span>
              )}
            </li>
          ))}
        </ul>
      )}
      {canEdit && (
        <form
          className="flex flex-wrap items-start gap-2"
          onSubmit={(event) => {
            event.preventDefault();
            const apiKey = allowKeyEntry ? key.trim() : "";
            if (saving || (!apiKey && !canUseEnvironment)) return;
            setKey("");
            void save(
              { method: "setCloud", kind, enabled: true, ...(apiKey ? { api_key: apiKey } : {}) },
              managed === null ? `Saved ${name} API settings.` : `Updated the ${name} API key.`,
            );
          }}
        >
          {allowKeyEntry ? (
            <TextField
              value={key}
              onChange={(event) => setKey(event.target.value)}
              label={`${name} API key`}
              type="password"
              autoComplete="off"
              spellCheck={false}
              required={!canUseEnvironment}
              disabled={saving}
              hint={
                <>
                  Keys entered here use a private, unencrypted server file. For encrypted
                  credentials in sandboxed projects, use{" "}
                  <Link to="/settings/secrets" className="text-accent underline">
                    Settings → Secrets
                  </Link>{" "}
                  or Project settings.
                  {canUseEnvironment && (
                    <>
                      {" "}
                      Leave blank to use <code>{environment}</code> from the server environment.
                    </>
                  )}
                </>
              }
            />
          ) : (
            <p className="text-muted">
              Use a local, SSH or TLS connection to enter an API key.
              {canUseEnvironment && (
                <>
                  {" "}
                  The server can connect using <code>{environment}</code>.
                </>
              )}
            </p>
          )}
          {(allowKeyEntry || canUseEnvironment) && (
            <SettingRow inline id={`save-model-cloud:${kind}`}>
              <Button type="submit" size="sm" disabled={saving}>
                {managed === null ? `Connect ${name}` : `Replace ${name} API key`}
              </Button>
            </SettingRow>
          )}
        </form>
      )}
    </section>
  );
}
