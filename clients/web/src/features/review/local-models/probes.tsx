import type { AgentClient } from "@agentcode/client";
import { useState } from "react";
import { Button, Icon, SelectField } from "../../../common";
import { ErrorLine } from "../shared/ui";
import { type ProbeResult, type ProviderInput, probeModel } from "./model";

export function useModelProbe(client: AgentClient) {
  const [busy, setBusy] = useState<"discover" | "test" | null>(null);
  const [error, setError] = useState<unknown>(null);
  const [models, setModels] = useState<string[] | null>(null);
  const [result, setResult] = useState<ProbeResult | null>(null);

  function reset() {
    setModels(null);
    setResult(null);
    setError(null);
  }

  async function run(provider: ProviderInput, model?: string) {
    setBusy(model === undefined ? "discover" : "test");
    setError(null);
    if (model === undefined) setModels(null);
    else setResult(null);
    try {
      const response = await probeModel(client, provider, model);
      if (model === undefined) setModels(response.models);
      else setResult(response);
    } catch (error) {
      setError(error);
    } finally {
      setBusy(null);
    }
  }

  return { busy, error, models, result, run, reset, clearTest: () => setResult(null) };
}

type ModelProbe = ReturnType<typeof useModelProbe>;

export function Discovery({
  probe,
  disabled,
  label,
  run,
  model,
  onSelect,
}: {
  probe: ModelProbe;
  disabled: boolean;
  label: string;
  run: () => void;
  model?: string;
  onSelect?: (id: string) => void;
}) {
  const models = probe.models === null ? null : [...new Set(probe.models)];
  return (
    <div className="flex flex-col items-start gap-2">
      <Button size="sm" icon="refresh" disabled={disabled} onClick={run}>
        {probe.busy === "discover"
          ? "Discovering models…"
          : models === null
            ? label
            : "Refresh models"}
      </Button>
      {models !== null && models.length === 0 && (
        <p role="status" className="text-xs text-muted">
          The server returned no models. You can enter a model ID manually.
        </p>
      )}
      {models !== null &&
        models.length > 0 &&
        (onSelect ? (
          <div className="w-full">
            <SelectField
              label="Discovered models"
              disabled={disabled}
              value={models.includes(model ?? "") ? model : ""}
              onChange={(e) => onSelect(e.target.value)}
            >
              <option value="" disabled>
                Select a model
              </option>
              {models.map((id) => (
                <option key={id}>{id}</option>
              ))}
            </SelectField>
          </div>
        ) : (
          <details className="w-full rounded-md border border-line p-2">
            <summary className="cursor-pointer text-sm">
              {models.length} {models.length === 1 ? "model" : "models"} found
            </summary>
            <ul className="mt-2 max-h-32 space-y-1 overflow-auto font-mono text-xs break-all">
              {models.map((id) => (
                <li key={id}>{id}</li>
              ))}
            </ul>
          </details>
        ))}
    </div>
  );
}

const checks = [
  ["generation", "Generation"],
  ["streaming", "Streaming"],
  ["tools", "Tool calls"],
  ["usage", "Token usage"],
] as const;

export function ProbeFeedback({ probe }: { probe: ModelProbe }) {
  return (
    <>
      {probe.error !== null && <ErrorLine error={probe.error} />}
      {probe.result !== null && (
        <div role="status" className="flex flex-col gap-2 rounded-md border border-line p-3">
          <dl className="grid grid-cols-2 gap-3 text-xs sm:grid-cols-4">
            {checks.map(([key, label]) => {
              const passed = probe.result?.[key] === true;
              return (
                <div key={key}>
                  <dt className="font-medium">{label}</dt>
                  <dd className="mt-1 inline-flex items-center gap-1 text-muted">
                    {passed && <Icon name="check" className="text-accent" size={13} />}
                    {passed ? "Passed" : "Unconfirmed"}
                  </dd>
                </div>
              );
            })}
          </dl>
          {probe.result.message && <p className="text-xs text-muted">{probe.result.message}</p>}
        </div>
      )}
    </>
  );
}
