import type { Scope } from "@agentcode/protocol";
import { screen, within } from "@testing-library/react";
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
  testError,
}: {
  page?: string;
  scopes?: Scope[];
  providers?: Provider[];
  agents?: ModelAgent[];
  reservedIds?: string[];
  testError?: string;
} = {}) {
  let revision = 0;
  const models = ["local/reasoner", "fast-chat"];
  const snapshot = (): ModelSettings => ({
    revision: String(revision),
    providers,
    agents,
    reserved_ids: reservedIds,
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

it("discovers an endpoint's models, saves it, and configures and tests Nullius", async () => {
  const server = setup({ page: "agents" });
  const user = userEvent.setup();
  await user.click(
    await screen.findByRole("link", { name: "Manage model servers and model-backed agents" }),
  );
  await user.click(await screen.findByRole("button", { name: "Add model server" }));
  const add = within(screen.getByRole("dialog", { name: "Add model server" }));
  await user.type(add.getByLabelText("Server ID"), lan.id);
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

  await user.click(screen.getByRole("button", { name: "Set up Nullius" }));
  const agent = within(screen.getByRole("dialog", { name: "Set up Nullius" }));
  expect((agent.getByLabelText("Agent ID") as HTMLInputElement).readOnly).toBe(true);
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
  expect(await screen.findByRole("listitem", { name: "Nullius" })).toBeTruthy();
  expect(server.requests("localModels/setAgent")[0]?.params).toEqual({
    revision: "1",
    agent: {
      id: "nullius",
      name: "Nullius",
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
