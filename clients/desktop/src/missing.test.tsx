// The "program not found" screen comes before the web app, so the Vim keys are not there:
// it is used with Tab, Enter and Escape. The focus starts on its one action.

import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { MissingBinary } from "./missing";
import { INFO } from "./test/desktop";

describe("the missing program screen", () => {
  it("starts on Continue; Escape continues, once", () => {
    const onContinue = vi.fn();
    render(
      <MissingBinary info={{ ...INFO, binary: null }} reason="not found" onContinue={onContinue} />,
    );
    const action = screen.getByRole("button", { name: /Continue with servers/ });
    expect(document.activeElement).toBe(action);
    // The only Tab stop on the screen.
    expect(document.querySelectorAll("button, a[href], input, [tabindex]")).toHaveLength(1);
    fireEvent.keyDown(action, { key: "Escape" });
    fireEvent.keyDown(document.body, { key: "Escape" });
    fireEvent.click(action);
    expect(onContinue).toHaveBeenCalledTimes(1);
  });

  it("leaves Escape with a modifier, and Enter off the button, alone", () => {
    const onContinue = vi.fn();
    render(
      <MissingBinary info={{ ...INFO, binary: null }} reason="not found" onContinue={onContinue} />,
    );
    fireEvent.keyDown(document.body, { key: "Escape", shiftKey: true });
    fireEvent.keyDown(document.body, { key: "Enter" });
    expect(onContinue).not.toHaveBeenCalled();
  });
});
