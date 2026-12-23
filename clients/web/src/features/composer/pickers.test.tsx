// The model, effort and permission mode pickers: exactly what the capabilities offer,
// applied with `session/set_config`, saying when each change takes effect; full access
// asks first; a refused change says why.

import { ERROR_CODES } from "@agentcode/protocol";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { rpcError } from "../../test/fake-server";
import { effectText, modeLabel } from "./Pickers";
import { BARE_CAPS, CAPS, openSession, resetComposerState } from "./test-session";

beforeEach(resetComposerState);

function choices(select: HTMLElement): string[] {
  return within(select)
    .getAllByRole("option")
    .map((o) => o.textContent ?? "");
}

describe("the pickers", () => {
  it("offer exactly the model, effort and modes the capabilities list", async () => {
    await openSession({ config: { model: "mock-small", effort: "high" } });
    const model = await screen.findByLabelText<HTMLSelectElement>("Model");
    expect(choices(model)).toEqual(["Mock Small", "Mock Large"]);
    expect(model.selectedOptions[0]?.textContent).toBe("Mock Small");
    const effort = screen.getByLabelText<HTMLSelectElement>("Effort");
    expect(choices(effort)).toEqual(["Low", "High"]);
    expect(effort.selectedOptions[0]?.textContent).toBe("High");
    const mode = screen.getByLabelText<HTMLSelectElement>("Mode");
    expect(choices(mode)).toEqual(["Ask", "Accept edits", "Plan", "Auto", "Full access"]);
    // A boolean driver option is not one of these pickers.
    expect(screen.queryByLabelText("Verbose")).toBeNull();
  });

  it("are not shown when the capabilities offer none", async () => {
    await openSession({ caps: BARE_CAPS });
    await screen.findByLabelText("Prompt");
    expect(screen.queryByLabelText("Model")).toBeNull();
    expect(screen.queryByLabelText("Effort")).toBeNull();
    expect(screen.queryByLabelText("Mode")).toBeNull();
  });

  it("show only the ones offered, with only the modes offered", async () => {
    await openSession({
      caps: {
        ...BARE_CAPS,
        config: [CAPS.config[1] as (typeof CAPS.config)[number]],
        permission_modes: ["ask", "plan", "some_new_mode"],
      },
    });
    await screen.findByLabelText("Prompt");
    expect(screen.queryByLabelText("Model")).toBeNull();
    expect(choices(screen.getByLabelText("Effort"))).toEqual(["Low", "High"]);
    // A mode this version does not know is offered under its own name.
    expect(choices(screen.getByLabelText("Mode"))).toEqual(["Ask", "Plan", "some_new_mode"]);
  });

  it("apply a choice with session/set_config and say when it takes effect", async () => {
    const s = await openSession({
      handler: (req) =>
        req.method === "session/set_config"
          ? {
              config: { model: req.params.value },
              effect: req.params.key === "model" ? "next_turn" : "restart_required",
            }
          : {},
    });
    const user = userEvent.setup();
    const model = await screen.findByLabelText<HTMLSelectElement>("Model");
    await user.selectOptions(model, "Mock Large");
    await waitFor(() => expect(s.calls("session/set_config")).toHaveLength(1));
    expect(s.calls("session/set_config")[0]).toEqual(
      expect.objectContaining({ session_id: "ses_0001", key: "model", value: "mock-large" }),
    );
    expect(await screen.findByText("Model: applies from the next turn.")).toBeTruthy();
    expect(model.selectedOptions[0]?.textContent).toBe("Mock Large");

    await user.selectOptions(screen.getByLabelText("Effort"), "High");
    expect(
      await screen.findByText("Effort: applies after the agent restarts, between turns."),
    ).toBeTruthy();
    expect(s.calls("session/set_config")[1]).toEqual(
      expect.objectContaining({ key: "effort", value: "high" }),
    );

    await user.selectOptions(screen.getByLabelText("Mode"), "Plan");
    await waitFor(() => expect(s.calls("session/set_config")).toHaveLength(3));
    expect(s.calls("session/set_config")[2]).toEqual(
      expect.objectContaining({ key: "permission_mode", value: "plan" }),
    );
  });

  it("warns before sending the conversation to another provider", async () => {
    const s = await openSession({
      config: { model: "desk/local" },
      caps: {
        ...BARE_CAPS,
        config: [
          {
            key: "model",
            kind: "select",
            label: "Model",
            choices: ["desk/local", "work/gpt-text"].map((value) => ({ label: value, value })),
          },
        ],
      },
      handler: () => ({ config: { model: "work/gpt-text" }, effect: "next_turn" }),
    });
    const user = userEvent.setup();
    const model = await screen.findByLabelText<HTMLSelectElement>("Model");
    await user.selectOptions(model, "work/gpt-text");
    const dialog = await screen.findByRole("dialog", { name: "Switch model providers?" });
    expect(s.calls("session/set_config")).toHaveLength(0);
    await user.click(within(dialog).getByRole("button", { name: "Switch provider" }));
    await waitFor(() => expect(s.calls("session/set_config")[0]?.value).toBe("work/gpt-text"));
  });

  it("ask before full access", async () => {
    const s = await openSession({
      handler: (req) =>
        req.method === "session/set_config" ? { config: {}, effect: "immediate" } : {},
    });
    const user = userEvent.setup();
    const mode = await screen.findByLabelText<HTMLSelectElement>("Mode");
    await user.selectOptions(mode, "Full access");
    const dialog = await screen.findByRole("dialog", { name: "Give the agent full access?" });
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(s.calls("session/set_config")).toHaveLength(0);
    expect(mode.selectedOptions[0]?.textContent).toBe("Ask");

    await user.selectOptions(mode, "Full access");
    await user.click(
      within(await screen.findByRole("dialog")).getByRole("button", { name: "Allow full access" }),
    );
    await waitFor(() => expect(s.calls("session/set_config")).toHaveLength(1));
    expect(s.calls("session/set_config")[0]).toEqual(
      expect.objectContaining({ key: "permission_mode", value: "full_access" }),
    );
    expect(await screen.findByText("Mode: applied now.")).toBeTruthy();
  });

  it("say what the server said when a change is refused, and keep the old value", async () => {
    await openSession({
      handler: (req) => {
        if (req.method === "session/set_config") {
          throw rpcError(ERROR_CODES.unsupported, "the agent cannot change model now");
        }
        return {};
      },
    });
    const user = userEvent.setup();
    const model = await screen.findByLabelText<HTMLSelectElement>("Model");
    await user.selectOptions(model, "Mock Large");
    expect(
      await screen.findByText("Model not changed: the agent cannot change model now"),
    ).toBeTruthy();
    expect(model.selectedOptions[0]?.textContent).toBe("Mock Small");
  });

  it("describe effects and modes, unknown ones included", () => {
    expect(effectText("immediate")).toBe("applied now");
    expect(effectText("next_turn")).toBe("applies from the next turn");
    expect(effectText("something_new")).toBe("applies after the agent restarts, between turns");
    expect(modeLabel("accept_edits")).toBe("Accept edits");
    expect(modeLabel("custom")).toBe("custom");
  });
});
