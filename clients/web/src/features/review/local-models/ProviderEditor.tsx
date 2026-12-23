import type { AgentClient } from "@agentcode/client";
import { useId, useRef, useState } from "react";
import { Button, Dialog, TextField } from "../../../common";
import { ErrorLine } from "../shared/ui";
import {
  ID_HINT,
  ID_PATTERN,
  keyEnvironment,
  type Provider,
  type ProviderInput,
  providerInput,
} from "./model";
import { Discovery, ProbeFeedback, useModelProbe } from "./probes";

function suggestId(existingIds: readonly string[]): string {
  if (!existingIds.includes("local")) return "local";
  let suffix = 2;
  while (existingIds.includes(`local-${suffix}`)) suffix++;
  return `local-${suffix}`;
}

function usesRemoteHttp(address: string): boolean {
  try {
    const { protocol, hostname } = new URL(address);
    const loopback =
      hostname === "localhost" ||
      hostname === "localhost." ||
      hostname === "[::1]" ||
      (hostname.startsWith("127.") && /^(?:\d+\.){3}\d+$/.test(hostname)) ||
      /^\[::ffff:7f[0-9a-f]{2}:[0-9a-f]+\]$/.test(hostname);
    return protocol === "http:" && !loopback;
  } catch {
    return false;
  }
}

export function ProviderEditor({
  client,
  provider,
  existingIds,
  saving,
  error,
  onClose,
  onSave,
}: {
  client: AgentClient;
  provider: Provider | null;
  existingIds: readonly string[];
  saving: boolean;
  error: unknown;
  onClose: () => void;
  onSave: (data: ProviderInput) => void;
}) {
  const [draft, setDraft] = useState<ProviderInput>(() =>
    provider
      ? providerInput(provider)
      : { id: suggestId(existingIds), base_url: "", auth: false, stream_usage: false },
  );
  const probe = useModelProbe(client);
  const form = useRef<HTMLFormElement>(null);
  const formId = useId();
  const readonly = provider?.readonly ?? false;
  const pending = saving || probe.busy !== null;
  const duplicate = provider === null && existingIds.includes(draft.id);
  const change = (patch: Partial<ProviderInput>) => {
    setDraft((old) => ({ ...old, ...patch }));
    probe.reset();
  };
  const details = { ...draft, base_url: draft.base_url.trim() };
  return (
    <Dialog
      open
      title={
        readonly
          ? `Model server · ${draft.id}`
          : provider
            ? "Edit model server"
            : "Add model server"
      }
      onClose={() => {
        if (!saving) onClose();
      }}
      footer={
        <>
          <Button onClick={onClose} disabled={saving}>
            {readonly ? "Done" : "Cancel"}
          </Button>
          {!readonly && (
            <Button form={formId} type="submit" variant="primary" disabled={pending || duplicate}>
              {saving ? "Saving…" : "Save server"}
            </Button>
          )}
        </>
      }
    >
      <form
        className="flex flex-col gap-3"
        ref={form}
        id={formId}
        onSubmit={(event) => {
          event.preventDefault();
          if (!readonly && !pending && !duplicate) onSave(details);
        }}
      >
        {readonly && (
          <p className="text-sm text-muted">
            This endpoint is managed in the server configuration.
          </p>
        )}
        <fieldset disabled={pending} className="flex flex-col gap-3">
          <TextField
            label="Server ID"
            value={draft.id}
            required
            readOnly={provider !== null}
            pattern={ID_PATTERN}
            maxLength={63}
            spellCheck={false}
            autoCapitalize="none"
            hint={provider === null ? ID_HINT : undefined}
            error={duplicate ? "This server ID is already in use." : null}
            onChange={(event) => change({ id: event.target.value })}
          />
          <TextField
            label="OpenAI-compatible base URL"
            value={draft.base_url}
            required
            readOnly={readonly}
            type="url"
            spellCheck={false}
            autoCapitalize="none"
            placeholder="http://localhost:11434/v1"
            hint={
              <>
                Use an HTTP or HTTPS address reachable from the agentcode server. Include the API
                path, usually /v1.
                {usesRemoteHttp(details.base_url) && (
                  <span className="mt-1 block text-warn">
                    Prompts, code and any API key will be sent unencrypted over HTTP.
                  </span>
                )}
              </>
            }
            onChange={(event) => change({ base_url: event.target.value })}
          />
          <label className="flex items-start gap-2 text-sm">
            <input
              className="mt-1 accent-accent"
              type="checkbox"
              checked={draft.auth}
              disabled={readonly}
              onChange={(event) => change({ auth: event.target.checked })}
            />
            <span>
              Use a server-side API key
              {draft.auth && !readonly && (
                <span className="mt-1 block text-xs text-muted">
                  Set <code className="break-all">{keyEnvironment(draft.id)}</code> in the agentcode
                  server’s environment.
                </span>
              )}
            </span>
          </label>
          <label className="flex items-start gap-2 text-sm">
            <input
              className="mt-1 accent-accent"
              type="checkbox"
              checked={draft.stream_usage}
              disabled={readonly}
              onChange={(event) => change({ stream_usage: event.target.checked })}
            />
            <span>
              Request token usage in streamed replies
              <span className="mt-1 block text-xs text-muted">
                Enable this if the endpoint supports <code>stream_options.include_usage</code>.
              </span>
            </span>
          </label>
        </fieldset>
        <div className="border-t border-line pt-3">
          <Discovery
            probe={probe}
            disabled={pending || !draft.id || !draft.base_url}
            label="Test connection & discover models"
            run={() => {
              if (form.current?.reportValidity()) void probe.run(details);
            }}
          />
        </div>
        <ProbeFeedback probe={probe} />
        {error !== null && <ErrorLine error={error} />}
      </form>
    </Dialog>
  );
}
