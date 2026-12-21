import type { AgentClient } from "@agentcode/client";
import { useId, useState } from "react";
import { Button, Dialog, SelectField, TextAreaField, TextField } from "../../../common";
import { ErrorLine } from "../shared/ui";
import { ID_HINT, ID_PATTERN, type ModelAgent, type Provider, providerInput } from "./model";
import { Discovery, ProbeFeedback, useModelProbe } from "./probes";
import { type ToolCatalog, ToolSettings } from "./ToolSettings";

const limits = [
  { id: "context_tokens", label: "Input context tokens", min: 1024, max: 16_777_216 },
  { id: "max_output_tokens", label: "Maximum output tokens", min: 1, max: 1_048_576 },
  { id: "max_model_calls", label: "Maximum model calls per turn", min: 1, max: 1000 },
] as const;

const modes = {
  ask: "Ask before changes",
  accept_edits: "Accept file edits",
  plan: "Plan only",
  full_access: "Full access",
};

export function AgentEditor({
  client,
  initial,
  providers,
  unavailableIds,
  toolCatalog,
  editing,
  lockedId,
  saving,
  error,
  onClose,
  onSave,
}: {
  client: AgentClient;
  initial: ModelAgent;
  providers: readonly Provider[];
  unavailableIds: readonly string[];
  toolCatalog: ToolCatalog;
  editing: boolean;
  lockedId: boolean;
  saving: boolean;
  error: unknown;
  onClose: () => void;
  onSave: (draft: ModelAgent) => void;
}) {
  const [draft, setDraft] = useState(initial);
  const formId = useId();
  const probe = useModelProbe(client);
  const pending = saving || probe.busy !== null;
  const provider = providers.find((p) => p.id === draft.provider);
  const endpoint = provider === undefined ? null : providerInput(provider);
  const duplicate = !editing && unavailableIds.includes(draft.id);
  const valid = !duplicate && !!draft.name.trim() && !!draft.model.trim() && endpoint !== null;
  const change = (patch: Partial<ModelAgent>) => setDraft((old) => ({ ...old, ...patch }));
  const usingAdvanced =
    initial.titles ||
    initial.tools !== undefined ||
    (initial.mcp?.length ?? 0) > 0 ||
    initial.permission_mode !== "ask" ||
    limits.some(({ id }) => initial[id] !== undefined);
  return (
    <Dialog
      open
      wide
      title={
        editing ? "Edit model-backed agent" : lockedId ? "Set up Nullius" : "Add model-backed agent"
      }
      onClose={() => {
        if (!saving) onClose();
      }}
      footer={
        <>
          <Button onClick={onClose} disabled={saving}>
            Cancel
          </Button>
          <Button form={formId} type="submit" variant="primary" disabled={pending || !valid}>
            {saving ? "Saving…" : "Save agent"}
          </Button>
        </>
      }
    >
      <form
        id={formId}
        className="flex flex-col gap-4"
        onSubmit={(event) => {
          event.preventDefault();
          if (!pending && valid) {
            onSave({
              ...draft,
              name: draft.name.trim(),
              model: draft.model.trim(),
              instructions: draft.instructions?.trim() ? draft.instructions : undefined,
            });
          }
        }}
      >
        <fieldset className="flex flex-col gap-3" disabled={pending}>
          <div className="grid gap-3 sm:grid-cols-2">
            <TextField
              label="Display name"
              required
              value={draft.name}
              onChange={(event) => change({ name: event.target.value })}
            />
            <TextField
              label="Agent ID"
              required
              readOnly={editing || lockedId}
              value={draft.id}
              pattern={ID_PATTERN}
              maxLength={63}
              autoCapitalize="none"
              spellCheck={false}
              hint={editing || lockedId ? undefined : ID_HINT}
              error={duplicate ? "This agent ID is already in use." : null}
              onChange={(event) => change({ id: event.target.value })}
            />
          </div>
          <SelectField
            label="Model server"
            value={provider?.id ?? ""}
            required
            onChange={(event) => {
              change({ provider: event.target.value, model: "" });
              probe.reset();
            }}
          >
            <option value="" disabled>
              Select a server
            </option>
            {providers.map((entry) => (
              <option key={entry.id} value={entry.id}>
                {entry.id}
              </option>
            ))}
          </SelectField>
          <Discovery
            probe={probe}
            disabled={pending || endpoint === null}
            label="Discover models"
            model={draft.model}
            onSelect={(model) => {
              change({ model });
              probe.clearTest();
            }}
            run={() => {
              if (endpoint) void probe.run(endpoint);
            }}
          />
          <TextField
            label="Model ID"
            value={draft.model}
            required
            autoCapitalize="none"
            spellCheck={false}
            hint="Choose a discovered model or enter the exact ID your endpoint accepts."
            onChange={(event) => {
              change({ model: event.target.value });
              probe.clearTest();
            }}
          />
          <div className="flex flex-wrap items-center gap-2">
            <Button
              size="sm"
              icon="execute"
              disabled={pending || endpoint === null || !draft.model.trim()}
              onClick={() => {
                if (endpoint) void probe.run(endpoint, draft.model.trim());
              }}
            >
              {probe.busy === "test" ? "Testing model…" : "Test model"}
            </Button>
            <p className="text-xs text-muted">Sends a synthetic prompt to the selected model.</p>
          </div>
          <ProbeFeedback probe={probe} />
          <TextAreaField
            label="Custom system instructions"
            rows={4}
            value={draft.instructions ?? ""}
            hint="Replaces the built-in system instructions. Project instructions still apply."
            onChange={(event) => change({ instructions: event.target.value })}
          />
          <details
            className="rounded-md border border-line px-3 py-2"
            open={usingAdvanced || undefined}
          >
            <summary className="cursor-pointer text-sm font-medium">Advanced settings</summary>
            <div className="mt-3 flex flex-col gap-3">
              <SelectField
                label="Permission mode"
                value={draft.permission_mode}
                onChange={(event) => change({ permission_mode: event.target.value })}
              >
                {Object.entries(modes).map(([id, label]) => (
                  <option key={id} value={id}>
                    {label}
                  </option>
                ))}
              </SelectField>
              <label className="flex items-start gap-2 text-sm">
                <input
                  className="mt-1 accent-accent"
                  type="checkbox"
                  checked={draft.titles}
                  onChange={(event) => change({ titles: event.target.checked })}
                />
                Generate session titles
              </label>
              <div className="grid gap-3 sm:grid-cols-3">
                {limits.map(({ id, label, min, max }) => (
                  <TextField
                    key={id}
                    label={label}
                    type="number"
                    min={min}
                    max={max}
                    step={1}
                    placeholder="Server default"
                    value={draft[id] ?? ""}
                    onChange={(event) =>
                      change({
                        [id]: event.target.value === "" ? undefined : event.target.valueAsNumber,
                      })
                    }
                  />
                ))}
              </div>
              <ToolSettings catalog={toolCatalog} agent={draft} onChange={change} />
            </div>
          </details>
        </fieldset>
        {error !== null && <ErrorLine error={error} />}
      </form>
    </Dialog>
  );
}
