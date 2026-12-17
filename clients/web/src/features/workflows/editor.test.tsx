import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { World } from "../../app/sidebar/test-world";
import { importToml } from "./model";

const button = (name: string | RegExp) => screen.getByRole("button", { name });
const sidebar = () => within(screen.getByTestId("sidebar"));
async function openWorkflows(user: ReturnType<typeof userEvent.setup>) {
  await user.click(button("Main menu"));
  await user.click(screen.getByRole("menuitem", { name: "Workflows" }));
}
const userSetup = async () => {
  const user = userEvent.setup();
  new World([], []).render();
  await openWorkflows(user);
  await screen.findByRole("heading", { name: "Workflows" });
  return user;
};

beforeEach(() => sessionStorage.clear());

describe("Workflows", () => {
  it("edits the connected steps, validates them and exports compatible TOML", async () => {
    const user = await userSetup();
    await user.click(screen.getByRole("radio", { name: /Never/ }));
    expect(screen.getByText("Keep session open")).toBeTruthy();
    await user.click(button("Add hook"));
    expect(document.activeElement).toBe(button(/^Events/));
    expect(button("Export TOML").hasAttribute("disabled")).toBe(true);
    expect(screen.queryByLabelText("sync.lost")).toBeNull();
    await user.click(screen.getByLabelText("turn.completed"));
    await user.click(button("Conditions"));
    await user.click(button("Successful turns only"));
    await user.click(button("Add condition"));
    expect(screen.getByText(/Use a JSON pointer/)).toBeTruthy();
    await user.type(screen.getByLabelText("JSON pointer 2"), "/seq");
    await user.selectOptions(screen.getByLabelText("Type 2"), "number");
    await user.type(screen.getByLabelText("Equals 2"), "42");
    await user.click(button("Run command"));
    await user.type(screen.getByLabelText("Executable"), "/opt/notify");
    await user.click(button("Add argument"));
    await user.type(screen.getByLabelText("Argument 1"), "hello world");
    await user.clear(screen.getByLabelText("Timeout (seconds)"));
    expect(button("Export TOML").hasAttribute("disabled")).toBe(true);
    await user.type(screen.getByLabelText("Timeout (seconds)"), "10");
    await user.click(button("Done"));
    await user.click(button("Export TOML"));
    const href = screen.getByRole("link", { name: "Download" }).getAttribute("href") ?? "";
    const toml = decodeURIComponent(href.slice(href.indexOf(",") + 1));
    expect(importToml(toml)).toEqual({
      archive: "never",
      hooks: [
        {
          on: ["turn.completed"],
          command: ["/opt/notify", "hello world"],
          timeout: "10",
          when: [
            { pointer: "/data/turn/status", kind: "string", value: "completed" },
            { pointer: "/seq", kind: "number", value: "42" },
          ],
        },
      ],
    });
    await user.click(button("Copy TOML"));
    expect(await navigator.clipboard.readText()).toBe(toml);
  });

  it("keeps invalid imports out of the draft and edits copies independently", async () => {
    const user = await userSetup();
    await user.click(button("Import TOML"));
    const input = screen.getByLabelText("Workflow TOML");
    fireEvent.change(input, { target: { value: '[workflows]\narchive_after_push="oops"' } });
    await user.click(button("Replace draft"));
    expect(screen.getByRole("alert").textContent).toContain("archive_after_push");
    fireEvent.change(input, {
      target: { value: '[[workflows.hooks]]\non=["*"]\ncommand=["/bin/program"]' },
    });
    await user.click(button("Replace draft"));
    await user.click(button("Duplicate hook 1"));
    await user.click(screen.getByLabelText("All events"));
    await user.click(screen.getByLabelText("request.opened"));
    expect(
      within(screen.getByRole("region", { name: "Hook 1" })).getByText("All events"),
    ).toBeTruthy();
    await user.click(button("Delete hook 1"));
    await user.click(button("Cancel"));
    expect(button("Delete hook 2")).toBeTruthy();
    await user.click(button("Delete hook 1"));
    await user.click(button("Delete hook"));
    expect(screen.queryByRole("region", { name: "Hook 2" })).toBeNull();
    expect(screen.getByText("request.opened")).toBeTruthy();
  });

  it("previews only the workflow section from a local config file", async () => {
    const user = await userSetup();
    await user.click(button("Import TOML"));
    const file = new File(
      ['token="private"\n[workflows]\narchive_after_push="never"'],
      "config.toml",
    );
    await user.upload(screen.getByLabelText("Choose TOML file"), file);
    const input = screen.getByLabelText<HTMLTextAreaElement>("Workflow TOML");
    await waitFor(() => expect(input.value).toContain("never"));
    expect(input.value).not.toContain("private");
    await user.click(button("Replace draft"));
    expect(screen.getByText("Keep session open")).toBeTruthy();
  });

  it("restores unfinished edits after navigating away", async () => {
    const user = await userSetup();
    await user.click(button("Add hook"));
    await user.click(screen.getByLabelText("workspace.pushed"));
    await user.click(sidebar().getByRole("link", { name: "Settings" }));
    await screen.findByRole("heading", { name: "Connection" });
    await openWorkflows(user);
    expect(await screen.findByText("workspace.pushed")).toBeTruthy();
    expect(button("Export TOML").hasAttribute("disabled")).toBe(true);
  });
});
