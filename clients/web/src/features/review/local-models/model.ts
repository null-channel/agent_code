// CONTRACT: adapter for the server-local model configuration methods.
import { type AgentClient, isRpcError } from "@agentcode/client";

export interface ProviderInput {
  id: string;
  base_url: string;
  auth: boolean;
  stream_usage: boolean;
}

export interface Provider extends ProviderInput {
  readonly: boolean;
}

export interface ModelAgent {
  id: string;
  name: string;
  provider: string;
  model: string;
  permission_mode: string;
  titles: boolean;
  instructions?: string | undefined;
  context_tokens?: number;
  max_output_tokens?: number;
  max_model_calls?: number;
  tools?: string[] | undefined;
  mcp?: string[] | undefined;
}

export type CloudKind = "openai" | "anthropic";

export interface CloudProvider {
  kind: CloudKind;
  configured: string[];
  managed: string | null;
  key_available: boolean;
}

export interface ModelSettings {
  revision: string;
  providers: Provider[];
  agents: ModelAgent[];
  reserved_ids: string[];
  allow_key_entry?: boolean;
  cloud?: CloudProvider[];
  tools?: string[];
  mcp_servers?: string[];
}

export interface ProbeResult {
  models: string[];
  generation: boolean;
  streaming: boolean;
  tools: boolean;
  usage: boolean;
  message?: string | null;
}

export const MODEL_SETTINGS_PATH = "/settings/model-servers";
export const ID_PATTERN = "[a-z][a-z0-9_\\-]{0,62}";
const ID = /^[a-z][a-z0-9_-]{0,62}$/;
export const ID_HINT =
  "Start with a lowercase letter. Use up to 63 letters, digits, underscores or hyphens.";

export function keyEnvironment(id: string): string {
  const suffix = ID.test(id) ? id.toUpperCase().replaceAll("-", "_") : "<SERVER_ID>";
  return `AGENTCODE_MODEL_KEY_${suffix}`;
}

export function providerInput(provider: Provider): ProviderInput {
  const { id, base_url, auth, stream_usage } = provider;
  return { id, base_url, auth, stream_usage };
}

export function newAgent(provider: string): ModelAgent {
  return {
    id: "",
    name: "",
    provider,
    model: "",
    permission_mode: "ask",
    titles: false,
  };
}

export type ModelChange =
  | { method: "setProvider"; provider: ProviderInput }
  | { method: "setCloud"; kind: CloudKind; enabled: boolean; api_key?: string }
  | { method: "setAgent"; agent: ModelAgent }
  | { method: "removeProvider" | "removeAgent"; id: string };

export async function modelSettings(
  client: AgentClient,
  update?: { revision: string; change: ModelChange },
): Promise<ModelSettings> {
  try {
    let value: unknown;
    if (update) {
      const { method, ...params } = update.change;
      value = await client.callRaw(`localModels/${method}`, {
        revision: update.revision,
        ...params,
      });
    } else {
      value = await client.callRaw("localModels/get", {});
    }
    const result = value as ModelSettings | null;
    if (
      typeof result?.revision !== "string" ||
      !Array.isArray(result.providers) ||
      !Array.isArray(result.agents) ||
      !Array.isArray(result.reserved_ids)
    ) {
      throw new Error("The server returned an invalid model settings response.");
    }
    return result;
  } catch (error) {
    if (isRpcError(error, "method_not_found")) {
      throw new Error("This agentcode server does not support Model Servers settings.");
    }
    throw error;
  }
}

export async function probeModel(
  client: AgentClient,
  provider: ProviderInput,
  model?: string,
): Promise<ProbeResult> {
  const result = (await client.callRaw(
    "localModels/test",
    { provider, ...(model === undefined ? {} : { model }) },
    { timeoutMs: 120_000 },
  )) as ProbeResult | null;
  if (
    !Array.isArray(result?.models) ||
    typeof result.generation !== "boolean" ||
    typeof result.streaming !== "boolean" ||
    typeof result.tools !== "boolean" ||
    typeof result.usage !== "boolean"
  ) {
    throw new Error("The server returned an invalid model test response.");
  }
  return result;
}
