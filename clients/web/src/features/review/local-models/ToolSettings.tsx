import type { ModelAgent } from "./model";

function ToolChoices({
  available,
  selected,
  disabled = false,
  onChange,
}: {
  available: readonly string[];
  selected: readonly string[];
  disabled?: boolean;
  onChange: (next: string[]) => void;
}) {
  const choices = [...new Set([...available, ...selected])];
  return (
    <div className="grid gap-x-4 gap-y-1.5 sm:grid-cols-2">
      {choices.map((name) => (
        <label key={name} className="flex min-w-0 items-start gap-2 text-sm">
          <input
            className="mt-1 accent-accent"
            type="checkbox"
            disabled={disabled}
            checked={selected.includes(name)}
            onChange={(event) =>
              onChange(
                event.target.checked
                  ? [...selected, name]
                  : selected.filter((item) => item !== name),
              )
            }
          />
          <span className="break-all">
            <code>{name}</code>
            {!available.includes(name) && <span className="text-muted"> (unavailable)</span>}
          </span>
        </label>
      ))}
    </div>
  );
}

export interface ToolCatalog {
  tools?: string[] | undefined;
  mcpServers?: string[] | undefined;
}

export function ToolSettings({
  catalog,
  agent,
  onChange,
}: {
  catalog: ToolCatalog;
  agent: ModelAgent;
  onChange: (patch: Partial<ModelAgent>) => void;
}) {
  const { tools, mcpServers } = catalog;
  return (
    <>
      {tools !== undefined && (
        <fieldset className="flex flex-col gap-2 border-t border-line pt-2">
          <legend className="text-sm font-medium">Built-in tools</legend>
          <label className="flex items-start gap-2 text-sm">
            <input
              className="mt-1 accent-accent"
              type="checkbox"
              checked={agent.tools === undefined}
              onChange={(event) =>
                onChange({ tools: event.target.checked ? undefined : tools.slice() })
              }
            />
            <span>
              Use all built-in tools
              <span className="mt-1 block text-xs text-muted">
                Includes new built-in tools as they become available.
              </span>
            </span>
          </label>
          <ToolChoices
            available={tools}
            selected={agent.tools ?? tools}
            disabled={agent.tools === undefined}
            onChange={(selected) => onChange({ tools: selected })}
          />
        </fieldset>
      )}
      {mcpServers !== undefined && (
        <fieldset className="flex flex-col gap-2 border-t border-line pt-2">
          <legend className="text-sm font-medium">MCP servers</legend>
          {mcpServers.length === 0 && !agent.mcp?.length ? (
            <p className="text-xs text-muted">
              No MCP servers configured on this agentcode server.
            </p>
          ) : (
            <ToolChoices
              available={mcpServers}
              selected={agent.mcp ?? []}
              onChange={(selected) => onChange({ mcp: selected.length ? selected : undefined })}
            />
          )}
        </fieldset>
      )}
    </>
  );
}
