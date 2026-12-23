import type { Scope } from "@agentcode/protocol";
import { fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";
import { type Received, rpcError } from "../../../test/fake-server";
import { renderApp, savedServer } from "../../../test/render";
import type { ModelAgent, ModelSettings, Provider, ProviderInput } from "../local-models/model";
import { sessionServer } from "./helpers";

function setup({
  page = "model-servers",
  scopes,
  providers = [],
  agents = [],
  reservedIds = [],
  tools,
  mcpServers,
  testError,
  cloud = [],
  allowKeyEntry = true,
}: {
  page?: string;
  scopes?: Scope[];
  providers?: Provider[];
  agents?: ModelAgent[];
  reservedIds?: string[];
  tools?: string[];
  mcpServers?: string[];
  testError?: string;
  cloud?: NonNullable<ModelSettings["cloud"]>;
  allowKeyEntry?: boolean;
} = {}) {
  let revision = 0;
  const models = ["local/reasoner", "fast-chat"];
  const snapshot = (): ModelSettings => ({
    revision: String(revision),
    providers,
    agents,
    cloud,
    allow_key_entry: allowKeyEntry,
    reserved_ids: reservedIds,
    ...(tools === undefined ? {} : { tools }),
    ...(mcpServers === undefined ? {} : { mcp_servers: mcpServers }),
  });
  const handle = ({ method, params }: Received) => {
    if (method === "localModels/get") return snapshot();
    if (method === "localModels/test") {
      if (testError) throw rpcError(-32603, testError);
      return {
        models: params.model === undefined ? models : [],
        generation: params.model !== undefined,
        streaming: params.model !== undefined,
        tools: false,
        usage: params.model !== undefined,
      };
    }
    if (method.startsWith("localModels/") && params.revision !== String(revision)) {
      throw rpcError(-32602, "The settings changed. Reload and try again.");
    }
    switch (method) {
      case "localModels/setCloud":
        cloud = cloud.map((provider) =>
          provider.kind === params.kind
            ? {
                ...provider,
                configured: params.enabled ? [provider.kind] : [],
                managed: params.enabled ? provider.kind : null,
              }
            : provider,
        );
        break;
      case "localModels/setProvider": {
        const provider = params.provider as ProviderInput;
        providers = [
          ...providers.filter((p) => p.id !== provider.id),
          { ...provider, readonly: false },
        ];
        break;
      }
      case "localModels/setAgent": {
        const agent = params.agent as ModelAgent;
        agents = [...agents.filter((a) => a.id !== agent.id), agent];
        break;
      }
      case "localModels/removeProvider":
        providers = providers.filter((p) => p.id !== params.id);
        break;
      case "localModels/removeAgent":
        agents = agents.filter((a) => a.id !== params.id);
        break;
      default:
        return {};
    }
    revision += 1;
    return snapshot();
  };
  const { server } = sessionServer({ ...(scopes === undefined ? {} : { scopes }), handle });
  window.location.hash = `#/settings/${page}`;
  renderApp({ connectorFor: server.connectorFor, saved: [savedServer()] });
  return server;
}

const lan = {
  id: "lan-box",
  base_url: "http://192.168.1.10:8000/v1",
  auth: true,
  stream_usage: true,
};

it("discovers an endpoint's models, saves it, and optionally configures a custom agent", async () => {
  const server = setup({ page: "agents" });
  const user = userEvent.setup();
  await user.click(
    await screen.findByRole("link", { name: "Manage model servers and model-backed agents" }),
  );
  await user.click(await screen.findByRole("button", { name: "Add model server" }));
  const add = within(screen.getByRole("dialog", { name: "Add model server" }));
  const serverId = add.getByLabelText<HTMLInputElement>("Server ID");
  expect(serverId.value).toBe("local");
  await user.clear(serverId);
  await user.type(serverId, lan.id);
  await user.type(add.getByLabelText("OpenAI-compatible base URL"), lan.base_url);
  await user.click(add.getByRole("checkbox", { name: /Use a server-side API key/ }));
  expect(add.getByText("AGENTCODE_MODEL_KEY_LAN_BOX")).toBeTruthy();
  await user.click(add.getByRole("checkbox", { name: /Request token usage/ }));
  await user.click(add.getByRole("button", { name: "Test connection & discover models" }));
  expect(await add.findByText("2 models found")).toBeTruthy();
  expect(server.requests("localModels/test")[0]?.params).toEqual({ provider: lan });
  await user.click(add.getByRole("button", { name: "Save server" }));
  expect(await screen.findByRole("listitem", { name: lan.id })).toBeTruthy();
  expect(server.requests("localModels/setProvider")[0]?.params).toEqual({
    revision: "0",
    provider: lan,
  });

  expect(screen.getByText(/select Nullius and choose a model in the prompt picker/)).toBeTruthy();
  expect(server.requests("localModels/setAgent")).toHaveLength(0);
  await user.click(screen.getByRole("button", { name: "Add custom agent" }));
  const agent = within(screen.getByRole("dialog", { name: "Add model-backed agent" }));
  await user.type(agent.getByLabelText("Agent ID"), "custom");
  await user.type(agent.getByLabelText("Display name"), "Custom");
  await user.click(agent.getByRole("button", { name: "Discover models" }));
  await user.selectOptions(await agent.findByLabelText("Discovered models"), "local/reasoner");
  expect((agent.getByLabelText("Model ID") as HTMLInputElement).value).toBe("local/reasoner");
  await user.click(agent.getByRole("button", { name: "Test model" }));
  const feedback = within(await agent.findByRole("status"));
  expect(feedback.getAllByText("Passed")).toHaveLength(3);
  expect(feedback.getByText("Tool calls").parentElement?.textContent).toBe("Tool callsUnconfirmed");
  expect(server.requests("localModels/test")[2]?.params).toEqual({
    provider: lan,
    model: "local/reasoner",
  });
  await user.type(agent.getByLabelText("Custom system instructions"), "Prefer narrow changes.");
  await user.click(agent.getByText("Advanced settings"));
  await user.type(agent.getByLabelText("Input context tokens"), "16384");
  await user.selectOptions(agent.getByLabelText("Permission mode"), "plan");
  await user.click(agent.getByRole("button", { name: "Save agent" }));
  expect(await screen.findByRole("listitem", { name: "Custom" })).toBeTruthy();
  expect(server.requests("localModels/setAgent")[0]?.params).toEqual({
    revision: "1",
    agent: {
      id: "custom",
      name: "Custom",
      provider: lan.id,
      model: "local/reasoner",
      permission_mode: "plan",
      titles: false,
      context_tokens: 16384,
      instructions: "Prefer narrow changes.",
    },
  });
  expect(screen.queryByRole("button", { name: `Remove server ${lan.id}` })).toBeNull();
});

it("accepts a raw manual model ID and edits and removes custom agents and servers", async () => {
  const server = setup({ providers: [{ ...lan, readonly: false }], reservedIds: ["existing"] });
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Add custom agent" }));
  const add = within(screen.getByRole("dialog", { name: "Add model-backed agent" }));
  await user.type(add.getByLabelText("Display name"), "Local Reviewer");
  await user.type(add.getByLabelText("Agent ID"), "existing");
  expect(add.getByRole("alert").textContent).toContain("already in use");
  await user.clear(add.getByLabelText("Agent ID"));
  await user.type(add.getByLabelText("Agent ID"), "local_reviewer");
  await user.type(add.getByLabelText("Model ID"), "my-team/reviewer:next");
  await user.click(add.getByRole("button", { name: "Save agent" }));
  const card = within(await screen.findByRole("listitem", { name: "Local Reviewer" }));
  await user.click(card.getByRole("button", { name: "Edit agent" }));
  const edit = within(screen.getByRole("dialog", { name: "Edit model-backed agent" }));
  expect((edit.getByLabelText("Agent ID") as HTMLInputElement).readOnly).toBe(true);
  await user.clear(edit.getByLabelText("Model ID"));
  await user.type(edit.getByLabelText("Model ID"), "my-team/reviewer:stable");
  await user.click(edit.getByRole("button", { name: "Save agent" }));
  await card.findByText("my-team/reviewer:stable");
  expect(server.requests("localModels/test")).toHaveLength(0);

  await user.click(card.getByRole("button", { name: "Remove agent Local Reviewer" }));
  await user.click(
    within(screen.getByRole("dialog", { name: "Remove agent" })).getByRole("button", {
      name: "Remove",
    }),
  );
  const removeServer = await screen.findByRole("button", { name: `Remove server ${lan.id}` });
  expect(server.requests("localModels/removeAgent")[0]?.params).toEqual({
    id: "local_reviewer",
    revision: "2",
  });
  await user.click(removeServer);
  await user.click(
    within(screen.getByRole("dialog", { name: "Remove server" })).getByRole("button", {
      name: "Remove",
    }),
  );
  expect(await screen.findByText(/No endpoints configured/)).toBeTruthy();
  expect(server.requests("localModels/removeProvider")[0]?.params).toEqual({
    id: lan.id,
    revision: "3",
  });
});

it("allows testing a file-managed endpoint and shows failures", async () => {
  const server = setup({
    providers: [{ ...lan, readonly: true }],
    testError: "Endpoint unreachable",
  });
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "View and test" }));
  const dialog = within(screen.getByRole("dialog", { name: "Model server · lan-box" }));
  expect((dialog.getByLabelText("OpenAI-compatible base URL") as HTMLInputElement).readOnly).toBe(
    true,
  );
  expect(dialog.queryByRole("button", { name: "Save server" })).toBeNull();
  await user.click(dialog.getByRole("button", { name: "Test connection & discover models" }));
  expect((await dialog.findByRole("alert")).textContent).toContain("Endpoint unreachable");
  expect(server.requests("localModels/test")[0]?.params).toEqual({ provider: lan });
  expect(server.requests("localModels/setProvider")).toHaveLength(0);
});

it("omits Model Servers and sends no model settings requests without admin scope", async () => {
  const server = setup({ scopes: ["read", "operate"] });
  const user = userEvent.setup();
  expect(
    await screen.findByText('The "Model Servers" page is not available with this connection.'),
  ).toBeTruthy();
  const nav = within(screen.getByRole("navigation", { name: "Settings" }));
  expect(nav.queryByRole("link", { name: "Model Servers" })).toBeNull();
  await user.click(nav.getByRole("link", { name: "Agents" }));
  expect(await screen.findByRole("heading", { name: "Agents" })).toBeTruthy();
  expect(screen.queryByRole("link", { name: /Manage model servers/ })).toBeNull();
  expect(server.requests("localModels/get")).toHaveLength(0);
});

it("preserves the difference between all built-in tools and explicitly disabling them", async () => {
  const server = setup({
    providers: [{ ...lan, readonly: false }],
    agents: [
      {
        id: "local",
        name: "Local",
        provider: lan.id,
        model: "local/reasoner",
        permission_mode: "ask",
        titles: false,
      },
    ],
    tools: ["read_file", "edit_file"],
    mcpServers: ["docs"],
  });
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Edit agent" }));
  let dialog = within(screen.getByRole("dialog", { name: "Edit model-backed agent" }));
  await user.click(dialog.getByText("Advanced settings"));
  let all = dialog.getByRole<HTMLInputElement>("checkbox", { name: /Use all built-in tools/ });
  const read = dialog.getByRole<HTMLInputElement>("checkbox", { name: "read_file" });
  expect(all.checked).toBe(true);
  expect(read.checked).toBe(true);
  expect(read.disabled).toBe(true);
  expect(dialog.getByRole<HTMLInputElement>("checkbox", { name: "docs" }).checked).toBe(false);

  await user.click(all);
  await user.click(read);
  await user.click(dialog.getByRole("checkbox", { name: "edit_file" }));
  await user.click(dialog.getByRole("checkbox", { name: "docs" }));
  await user.click(dialog.getByRole("button", { name: "Save agent" }));
  await screen.findByText("Saved agent Local.");
  expect(server.requests("localModels/setAgent")[0]?.params.agent).toMatchObject({
    tools: [],
    mcp: ["docs"],
  });

  await user.click(screen.getByRole("button", { name: "Edit agent" }));
  dialog = within(screen.getByRole("dialog", { name: "Edit model-backed agent" }));
  all = dialog.getByRole<HTMLInputElement>("checkbox", { name: /Use all built-in tools/ });
  expect(all.checked).toBe(false);
  expect(dialog.getByRole<HTMLInputElement>("checkbox", { name: "read_file" }).checked).toBe(false);
  expect(dialog.getByRole<HTMLInputElement>("checkbox", { name: "docs" }).checked).toBe(true);
  await user.click(all);
  await user.click(dialog.getByRole("checkbox", { name: "docs" }));
  await user.click(dialog.getByRole("button", { name: "Save agent" }));
  await screen.findByText("Saved agent Local.");
  const updated = server.requests("localModels/setAgent")[1]?.params.agent;
  expect(updated).not.toHaveProperty("tools");
  expect(updated).not.toHaveProperty("mcp");
});

it("warns about non-loopback HTTP endpoints", async () => {
  setup();
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Add model server" }));
  const dialog = within(screen.getByRole("dialog", { name: "Add model server" }));
  const address = dialog.getByLabelText("OpenAI-compatible base URL");
  const warning = /Prompts, code and any API key will be sent unencrypted/;
  for (const value of [
    "http://localhost:8080/v1",
    "http://127.30.2.10:8080/v1",
    "http://[::1]:8080/v1",
    "http://[::ffff:127.0.0.1]:8080/v1",
    "https://192.168.1.10:8080/v1",
  ]) {
    fireEvent.change(address, { target: { value } });
    expect(dialog.queryByText(warning)).toBeNull();
  }
  for (const value of [
    "http://192.168.1.10:8080/v1",
    "http://[fd00::1]:8080/v1",
    "http://127.models.lan:8080/v1",
  ]) {
    fireEvent.change(address, { target: { value } });
    expect(dialog.getByText(warning)).toBeTruthy();
  }
});

it("connects and disconnects OpenAI using the server's API key", async () => {
  const server = setup({
    cloud: [{ kind: "openai", configured: [], managed: null, key_available: true }],
  });
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Connect OpenAI" }));
  await user.click(await screen.findByRole("button", { name: "Disconnect OpenAI" }));
  expect(await screen.findByRole("button", { name: "Connect OpenAI" })).toBeTruthy();
  expect(server.requests("localModels/setCloud").map(({ params }) => params)).toEqual([
    { revision: "0", kind: "openai", enabled: true },
    { revision: "1", kind: "openai", enabled: false },
  ]);
});

it("shows file-managed OpenAI providers and suggests an unused local server ID", async () => {
  setup({
    providers: [{ ...lan, id: "local", readonly: false }],
    cloud: [
      { kind: "openai", configured: ["openai", "local-2"], managed: null, key_available: true },
    ],
  });
  const user = userEvent.setup();
  const openai = within(await screen.findByRole("region", { name: "OpenAI" }));
  expect(openai.getAllByText("File-managed")).toHaveLength(2);
  expect(openai.queryByRole("button")).toBeNull();
  await user.click(screen.getByRole("button", { name: "Add model server" }));
  expect(screen.getByLabelText<HTMLInputElement>("Server ID").value).toBe("local-3");
});

it("accepts and replaces an Anthropic API key without retaining it in the input", async () => {
  const server = setup({
    cloud: [{ kind: "anthropic", configured: [], managed: null, key_available: false }],
  });
  const user = userEvent.setup();
  const key = await screen.findByLabelText<HTMLInputElement>("Anthropic API key");
  expect(key.type).toBe("password");
  await user.type(key, "example-key");
  await user.click(screen.getByRole("button", { name: "Connect Anthropic" }));
  const replace = await screen.findByRole("button", { name: "Replace Anthropic API key" });
  expect(key.value).toBe("");
  await user.type(key, "replacement-key");
  await user.click(replace);
  expect(await screen.findByText("Updated the Anthropic API key.")).toBeTruthy();
  expect(key.value).toBe("");
  expect(server.requests("localModels/setCloud").map(({ params }) => params)).toEqual([
    { revision: "0", kind: "anthropic", enabled: true, api_key: "example-key" },
    { revision: "1", kind: "anthropic", enabled: true, api_key: "replacement-key" },
  ]);
});

it("offers environment-based connection over connections that cannot accept keys", async () => {
  setup({
    cloud: [{ kind: "openai", configured: [], managed: null, key_available: true }],
    allowKeyEntry: false,
  });
  expect(await screen.findByText(/Use a local, SSH or TLS connection/)).toBeTruthy();
  expect(screen.queryByLabelText("OpenAI API key")).toBeNull();
  expect(screen.getByRole("button", { name: "Connect OpenAI" })).toBeTruthy();
});
