// Test helper: an agent that offers models, each with its own efforts, and the shared
// `model` and `effort` options (the effort option lists the default model's efforts).

import type { AgentInfo } from "@agentcode/protocol";
import { AGENT } from "../sidebar/test-world";

export const CODEX_LIKE: AgentInfo = {
  ...AGENT,
  id: "coder",
  name: "Coder",
  models: [
    { id: "big", name: "Big", default: true, efforts: ["low", "medium", "high"] },
    { id: "fast", name: "Fast", default: false, efforts: ["low", "xhigh"] },
    { id: "tiny", default: false, efforts: [] },
  ],
  config: [
    {
      key: "model",
      label: "Model",
      kind: "select",
      default: "big",
      choices: [
        { value: "big", label: "Big" },
        { value: "fast", label: "Fast" },
        { value: "tiny", label: "Tiny" },
      ],
    },
    {
      key: "effort",
      label: "Reasoning",
      kind: "select",
      default: "medium",
      choices: [
        { value: "low", label: "Low" },
        { value: "medium", label: "Medium" },
        { value: "high", label: "High" },
      ],
    },
  ],
};
