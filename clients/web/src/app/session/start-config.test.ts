// The model and effort a new session starts on: what is shown, what is sent, and what this
// browser remembers per agent.

import type { AgentInfo } from "@agentcode/protocol";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AGENT } from "../sidebar/test-world";
import { startPickers } from "./start-config";
import {
  MAX_AGENTS,
  parseStartMemory,
  rememberedStart,
  rememberStart,
  START_CONFIG_KEY,
  serializeStartMemory,
} from "./start-memory";
import { CODEX_LIKE } from "./start-test-agent";

afterEach(() => window.localStorage.removeItem(START_CONFIG_KEY));

describe("startPickers", () => {
  it("shows the agent's defaults and sends them: what is shown is what runs", () => {
    const p = startPickers(CODEX_LIKE, {}, undefined);
    expect(p.model?.label).toBe("Model");
    expect(p.model?.value).toBe("big");
    expect(p.model?.choices.map((c) => c.value)).toEqual(["big", "fast", "tiny"]);
    expect(p.effort?.label).toBe("Reasoning");
    expect(p.effort?.value).toBe("medium");
    expect(p.effort?.choices.map((c) => c.label)).toEqual(["Low", "Medium", "High"]);
    expect(p.config).toEqual({ model: "big", effort: "medium" });
    // Defaults are not a choice: nothing is remembered, so a changed default is followed.
    expect(p.chosen).toBeUndefined();
  });

  it("follows the model shown for the efforts, and never keeps one it lacks", () => {
    const fast = startPickers(CODEX_LIKE, { model: "fast", effort: "high" }, undefined);
    // Labelled from the effort option where it has the value, else as it is.
    expect(fast.effort?.choices).toEqual([
      { value: "low", label: "Low" },
      { value: "xhigh", label: "xhigh" },
    ]);
    // "high" is not offered, and the option's default is the default model's.
    expect(fast.effort?.value).toBeNull();
    // A picker on "Default" sends nothing: the agent decides.
    expect(fast.config).toEqual({ model: "fast" });
    expect(fast.chosen).toEqual({ model: "fast" });
    // A model without efforts has no effort picker.
    const tiny = startPickers(CODEX_LIKE, { model: "tiny", effort: "low" }, undefined);
    expect(tiny.effort).toBeNull();
    expect(tiny.config).toEqual({ model: "tiny" });
    // Back on a model that offers it, the pick holds again.
    const big = startPickers(CODEX_LIKE, { model: "big", effort: "high" }, undefined);
    expect(big.config).toEqual({ model: "big", effort: "high" });
  });

  it("starts on what is remembered while the agent still offers it", () => {
    const p = startPickers(CODEX_LIKE, {}, { model: "fast", effort: "xhigh" });
    expect(p.model?.value).toBe("fast");
    expect(p.effort?.value).toBe("xhigh");
    expect(p.config).toEqual({ model: "fast", effort: "xhigh" });
    expect(p.chosen).toEqual({ model: "fast", effort: "xhigh" });
    // A model no longer listed is ignored, and so is an effort the model shown lacks: the
    // defaults are shown, and sent as defaults.
    const gone = startPickers(CODEX_LIKE, {}, { model: "retired", effort: "xhigh" });
    expect(gone.model?.value).toBe("big");
    expect(gone.effort?.value).toBe("medium");
    expect(gone.config).toEqual({ model: "big", effort: "medium" });
    expect(gone.chosen).toBeUndefined();
    // A pick wins over memory; the effort beside it is the default model's default.
    const picked = startPickers(CODEX_LIKE, { model: "big" }, { model: "fast" });
    expect(picked.config).toEqual({ model: "big", effort: "medium" });
    expect(picked.chosen).toEqual({ model: "big" });
    // Only an effort was chosen: the default model shown beside it is sent with it.
    const effortOnly = startPickers(CODEX_LIKE, {}, { effort: "high" });
    expect(effortOnly.config).toEqual({ model: "big", effort: "high" });
    expect(effortOnly.chosen).toEqual({ effort: "high" });
  });

  it("builds the model choices from `models` when there is no model option", () => {
    const agent: AgentInfo = {
      ...AGENT,
      models: [
        { id: "m1", default: false, efforts: [] },
        { id: "m2", name: "Second", default: true, efforts: ["low"] },
      ],
    };
    const p = startPickers(agent, {}, undefined);
    expect(p.model?.label).toBe("Model");
    expect(p.model?.choices).toEqual([
      { value: "m1", label: "m1" },
      { value: "m2", label: "Second" },
    ]);
    expect(p.model?.value).toBe("m2");
    expect(p.config).toEqual({ model: "m2" });
    expect(p.effort?.label).toBe("Effort");
    // No effort option, so no default effort: "Default".
    expect(p.effort?.value).toBeNull();
    expect(startPickers(agent, { model: "m1" }, undefined).effort).toBeNull();
  });

  it("shows Default when the agent names no default model", () => {
    const agent: AgentInfo = {
      ...AGENT,
      config: [
        {
          key: "model",
          label: "Model",
          kind: "select",
          choices: [{ value: "x", label: "X" }],
        },
        {
          key: "effort",
          label: "Effort",
          kind: "select",
          default: "low",
          choices: [{ value: "low", label: "Low" }],
        },
      ],
    };
    const p = startPickers(agent, {}, undefined);
    expect(p.model?.value).toBeNull();
    // The agent decides the model, so its effort default is the one shown.
    expect(p.effort?.value).toBe("low");
    expect(p.config).toEqual({ effort: "low" });
  });

  it("has no pickers for an agent without models or options", () => {
    const p = startPickers(AGENT, { model: "x" }, { model: "y" });
    expect(p).toEqual({ model: null, effort: null, config: undefined, chosen: undefined });
    expect(startPickers(undefined, {}, undefined).model).toBeNull();
  });
});

describe("the remembered start", () => {
  it("is kept per agent, and forgotten when nothing was sent", () => {
    rememberStart("coder", { model: "fast", effort: "low" });
    rememberStart("other", { effort: "high" });
    expect(rememberedStart("coder")).toEqual({ model: "fast", effort: "low" });
    expect(rememberedStart("other")).toEqual({ effort: "high" });
    expect(rememberedStart("none")).toBeUndefined();
    rememberStart("coder", undefined);
    expect(rememberedStart("coder")).toBeUndefined();
    expect(rememberedStart("other")).toEqual({ effort: "high" });
  });

  it("ignores anything malformed", () => {
    expect(parseStartMemory("not json").size).toBe(0);
    expect(parseStartMemory("[1]").size).toBe(0);
    const m = parseStartMemory(
      JSON.stringify({ a: { model: 3, effort: "low" }, b: "x", c: {}, d: { model: "m", t: "x" } }),
    );
    expect([...m.entries()]).toEqual([
      ["a", { effort: "low", t: 0 }],
      ["d", { model: "m", t: 0 }],
    ]);
    window.localStorage.setItem(START_CONFIG_KEY, "{broken");
    expect(rememberedStart("a")).toBeUndefined();
    rememberStart("a", { model: "m" });
    expect(rememberedStart("a")).toEqual({ model: "m" });
  });

  it("treats an agent id spelled like an inherited name as any other", () => {
    rememberStart("__proto__", { model: "m" });
    expect(rememberedStart("__proto__")).toEqual({ model: "m" });
    expect(rememberedStart("constructor")).toBeUndefined();
  });

  it("keeps at most MAX_AGENTS, the newest", () => {
    const m = new Map(
      Array.from({ length: MAX_AGENTS + 5 }, (_, i) => [`a${i}`, { model: "m", t: i }] as const),
    );
    const kept = parseStartMemory(serializeStartMemory(m));
    expect(kept.size).toBe(MAX_AGENTS);
    expect(kept.has("a0")).toBe(false);
    expect(kept.has(`a${MAX_AGENTS + 4}`)).toBe(true);
  });

  it("survives storage that refuses", () => {
    const get = vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("denied");
    });
    const set = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("denied");
    });
    try {
      expect(() => rememberStart("coder", { model: "big" })).not.toThrow();
      expect(rememberedStart("coder")).toBeUndefined();
    } finally {
      get.mockRestore();
      set.mockRestore();
    }
  });
});
