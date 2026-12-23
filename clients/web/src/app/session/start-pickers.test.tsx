// A new session's model and effort, chosen before it starts: on a project's page and in the
// new-session dialog, sent with `session/create` and remembered per agent.

import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { AGENT, project, World } from "../sidebar/test-world";
import { blocksSessionStart, startPickers } from "./start-config";
import { START_CONFIG_KEY } from "./start-memory";
import { CODEX_LIKE } from "./start-test-agent";

afterEach(() => window.localStorage.removeItem(START_CONFIG_KEY));

function main() {
  return within(document.querySelector("[data-main-area]") as HTMLElement);
}

function select(scope: ReturnType<typeof within>, label: string): HTMLSelectElement {
  return scope.getByLabelText(label) as HTMLSelectElement;
}

function shown(el: HTMLSelectElement): string {
  return el.selectedOptions[0]?.textContent ?? "";
}

function options(el: HTMLSelectElement): string[] {
  return Array.from(el.options).map((o) => o.textContent ?? "");
}

async function openPage(setup?: (w: World) => void, scopes?: ("read" | "operate")[]) {
  window.location.hash = "#/p/prj_1";
  const w = new World([project("prj_1", "webapp")], [], scopes !== undefined ? { scopes } : {});
  w.agents = [CODEX_LIKE, AGENT];
  setup?.(w);
  w.render();
  await main().findByRole("heading", { level: 1, name: /webapp/ });
  await main().findByLabelText("Model");
  return w;
}

async function startFromPage(w: World, n: number) {
  const user = userEvent.setup();
  await user.click(main().getByRole("button", { name: "Start session" }));
  await waitFor(() => expect(w.calls("session/create")).toHaveLength(n));
  await waitFor(() => expect(window.location.hash).toMatch(/^#\/s\//));
  return w.calls("session/create")[n - 1];
}

describe("a new session's model and effort", () => {
  it("shows the agent's models and efforts, its defaults first, and sends what it shows", async () => {
    const w = await openPage();
    const model = select(main(), "Model");
    const effort = select(main(), "Reasoning");
    expect(options(model)).toEqual(["Big", "Fast", "Tiny"]);
    expect(shown(model)).toBe("Big");
    expect(options(effort)).toEqual(["Low", "Medium", "High"]);
    expect(shown(effort)).toBe("Medium");
    expect(model.disabled).toBe(false);
    const created = await startFromPage(w, 1);
    expect(created).toEqual(expect.objectContaining({ agent_id: "coder" }));
    // The page said Big and Medium, so the session is asked for Big and Medium: a default
    // left to the agent could turn out to be another model than the one shown.
    expect(created?.config).toEqual({ model: "big", effort: "medium" });
    // Nothing was chosen, so nothing is remembered.
    expect(window.localStorage.getItem(START_CONFIG_KEY)).toBeNull();
  });

  it("offers the efforts of the model picked and drops one it lacks", async () => {
    const user = userEvent.setup();
    const w = await openPage();
    await user.selectOptions(select(main(), "Reasoning"), "High");
    await user.selectOptions(select(main(), "Model"), "Fast");
    const effort = select(main(), "Reasoning");
    expect(options(effort)).toEqual(["Default", "Low", "xhigh"]);
    expect(shown(effort)).toBe("Default");
    await user.selectOptions(effort, "xhigh");
    // A model without efforts has no effort picker.
    await user.selectOptions(select(main(), "Model"), "Tiny");
    expect(main().queryByLabelText("Reasoning")).toBeNull();
    await user.selectOptions(select(main(), "Model"), "Fast");
    expect(shown(select(main(), "Reasoning"))).toBe("xhigh");
    const created = await startFromPage(w, 1);
    expect(created?.config).toEqual({ model: "fast", effort: "xhigh" });
  });

  it("remembers the choice per agent, on the page and in the dialog", async () => {
    const user = userEvent.setup();
    const w = await openPage();
    await user.selectOptions(select(main(), "Model"), "Fast");
    await user.selectOptions(select(main(), "Reasoning"), "Low");
    await startFromPage(w, 1);
    expect(JSON.parse(window.localStorage.getItem(START_CONFIG_KEY) ?? "{}").coder).toEqual(
      expect.objectContaining({ model: "fast", effort: "low" }),
    );

    // Back on the page (remounted): the agent starts where it was left.
    window.location.hash = "#/p/prj_1";
    await main().findByRole("heading", { level: 1, name: /webapp/ });
    expect(shown(select(main(), "Model"))).toBe("Fast");
    expect(shown(select(main(), "Reasoning"))).toBe("Low");
    // Another agent has none of it, and a pick on it is dropped when going back.
    await user.selectOptions(select(main(), "Agent"), "helper");
    expect(main().queryByLabelText("Model")).toBeNull();
    await user.selectOptions(select(main(), "Agent"), "coder");
    expect(shown(select(main(), "Model"))).toBe("Fast");

    // The dialog starts on it too, and sends it.
    await user.click(
      within(screen.getByTestId("sidebar")).getByRole("button", { name: "New session" }),
    );
    const dialog = within(await screen.findByRole("dialog", { name: "New session" }));
    await dialog.findByLabelText("Model");
    expect(shown(select(dialog, "Model"))).toBe("Fast");
    expect(shown(select(dialog, "Reasoning"))).toBe("Low");
    await user.click(dialog.getByRole("button", { name: "Start session" }));
    await waitFor(() => expect(w.calls("session/create")).toHaveLength(2));
    expect(w.calls("session/create")[1]?.config).toEqual({ model: "fast", effort: "low" });
  });

  it("sends picks from the dialog and remembers them for the page", async () => {
    const user = userEvent.setup();
    const w = await openPage();
    await user.click(
      within(screen.getByTestId("sidebar")).getByRole("button", { name: "New session" }),
    );
    const dialog = within(await screen.findByRole("dialog", { name: "New session" }));
    await user.selectOptions(await dialog.findByLabelText("Model"), "Tiny");
    expect(dialog.queryByLabelText("Reasoning")).toBeNull();
    await user.click(dialog.getByRole("button", { name: "Start session" }));
    await waitFor(() => expect(w.calls("session/create")).toHaveLength(1));
    expect(w.calls("session/create")[0]?.config).toEqual({ model: "tiny" });
    window.location.hash = "#/p/prj_1";
    await main().findByRole("heading", { level: 1, name: /webapp/ });
    expect(shown(select(main(), "Model"))).toBe("Tiny");
  });

  it("ignores a remembered model the agent no longer lists", async () => {
    window.localStorage.setItem(
      START_CONFIG_KEY,
      JSON.stringify({ coder: { model: "retired", effort: "high", t: 1 } }),
    );
    const w = await openPage();
    expect(shown(select(main(), "Model"))).toBe("Big");
    // The remembered effort is offered by the default model, so it holds.
    expect(shown(select(main(), "Reasoning"))).toBe("High");
    const created = await startFromPage(w, 1);
    // The default model shown beside it is sent too, and only the effort stays remembered.
    expect(created?.config).toEqual({ model: "big", effort: "high" });
    expect(JSON.parse(window.localStorage.getItem(START_CONFIG_KEY) ?? "{}").coder).toEqual(
      expect.objectContaining({ effort: "high" }),
    );
    expect(
      JSON.parse(window.localStorage.getItem(START_CONFIG_KEY) ?? "{}").coder,
    ).not.toHaveProperty("model");
  });

  it("shows no pickers for an agent without models", async () => {
    window.location.hash = "#/p/prj_1";
    const w = new World([project("prj_1", "webapp")], []);
    w.render();
    await main().findByLabelText("Agent");
    expect(main().queryByLabelText("Model")).toBeNull();
    expect(document.querySelector("[data-start-picker]")).toBeNull();
    const created = await startFromPage(w, 1);
    expect(created).not.toHaveProperty("config");
  });

  it("disables them without the operate scope", async () => {
    await openPage(undefined, ["read"]);
    expect(select(main(), "Model").disabled).toBe(true);
    expect(select(main(), "Reasoning").disabled).toBe(true);
  });
});

describe("a text model option", () => {
  const modelAgent = {
    ...CODEX_LIKE,
    config: [{ key: "model", label: "Model", kind: "text" }],
    models: [{ id: "local/coder", default: true, efforts: [] }],
  };

  it("requires a choice and offers discovered models on the project page", async () => {
    const user = userEvent.setup();
    window.localStorage.setItem(
      START_CONFIG_KEY,
      JSON.stringify({ coder: { model: "local/retired", t: 1 } }),
    );
    const w = await openPage((world) => {
      world.agents = [modelAgent];
    });
    const models = select(main(), "Model");
    expect(shown(models)).toBe("Choose a model");
    const submit = main().getByRole<HTMLButtonElement>("button", { name: "Start session" });
    expect(submit.disabled).toBe(true);
    await user.selectOptions(models, "Enter model ID…");
    await user.type(main().getByLabelText("Model"), "incomplete{Enter}");
    expect(w.calls("session/create")).toHaveLength(0);
    expect(submit.disabled).toBe(true);
    await user.click(main().getByRole("button", { name: "Browse models" }));
    const browse = select(main(), "Model");
    await user.selectOptions(browse, "local/coder");
    expect(shown(browse)).toBe("local/coder");
    expect((await startFromPage(w, 1))?.config).toEqual({ model: "local/coder" });
  });

  it("requires a new choice when the selected discovery result disappears", () => {
    const remembered = { model: "local/coder" };
    expect(startPickers(modelAgent, {}, remembered).config).toEqual(remembered);
    const result = startPickers(modelAgent, { model: "local/gone" }, remembered);
    expect(blocksSessionStart(result)).toBe(true);
    expect(result.config).toBeUndefined();
  });

  it("accepts a manual model in the dialog with no discovered models", async () => {
    const user = userEvent.setup();
    const w = await openPage((world) => {
      world.agents = [{ ...modelAgent, models: [] }];
    });
    await user.click(
      within(screen.getByTestId("sidebar")).getByRole("button", { name: "New session" }),
    );
    const dialog = within(await screen.findByRole("dialog", { name: "New session" }));
    expect(dialog.getByText(/Settings → Model Servers/)).toBeDefined();
    const submit = dialog.getByRole<HTMLButtonElement>("button", { name: "Start session" });
    expect(submit.disabled).toBe(true);
    await user.type(dialog.getByLabelText("Model"), "server/family/model");
    await user.click(submit);
    await waitFor(() => expect(w.calls("session/create")).toHaveLength(1));
    expect(w.calls("session/create")[0]?.config).toEqual({ model: "server/family/model" });
  });
});
