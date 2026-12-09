// A project's page says where the project is. With no other computers: its directory, as
// before. Once the server has other computers: each checkout with its computer's name, this
// computer first, and the sessions on another computer name it.

import { within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { project, summary, World } from "../sidebar/test-world";
import { HERE, MachineWorld, machine, REMOTE, there } from "./machine-world";

function main() {
  return within(document.querySelector("[data-main-area]") as HTMLElement);
}

function where(): string[] {
  return main()
    .queryAllByTestId("project-where")
    .map((li) => Array.from(li.children, (c) => c.textContent ?? "").join(" | "));
}

async function open(w: World, hash: string, name: RegExp): Promise<void> {
  window.location.hash = hash;
  w.render();
  await main().findByRole("heading", { level: 1, name });
}

describe("where a project is, on its page", () => {
  it("lists each checkout with its computer, this computer first", async () => {
    const w = new MachineWorld(
      [there(), HERE],
      [
        summary("ses_here", "prj_here", "Fix here", {}, 1),
        summary("ses_there", "prj_there", "Fix there", {}, 2),
      ],
      [machine("mch_laptop", "laptop")],
    );
    await open(w, "#/p/prj_there", /webapp/);
    await main().findByRole("link", { name: /Fix there/ });
    expect(where()).toEqual(["devbox | /home/me/webapp", "laptop | /Users/me/webapp"]);
    expect(main().getByText(REMOTE.url)).toBeTruthy();
    // The session on the laptop says so; the one here names no computer.
    const sessions = within(main().getByRole("region", { name: "Sessions" }));
    const computerOf = (name: RegExp) =>
      within(sessions.getByRole("link", { name })).queryByTestId("session-computer")?.textContent ??
      null;
    expect(computerOf(/Fix there/)).toBe("on laptop · ");
    expect(computerOf(/Fix here/)).toBeNull();
  });

  it("names the computer of a project that is only on this one, or only on another", async () => {
    const w = new MachineWorld(
      [project("prj_solo", "solo"), there()],
      [],
      [machine("mch_laptop", "laptop")],
    );
    await open(w, "#/p/prj_solo", /solo/);
    expect(where()).toEqual(["devbox | /home/me/solo"]);
    window.location.hash = "#/p/prj_there";
    await main().findByRole("heading", { level: 1, name: /webapp/ });
    expect(where()).toEqual(["laptop | /Users/me/webapp"]);
  });

  it("shows only the directory on a server without other computers", async () => {
    const w = new World([project("prj_a", "alpha", { remote: REMOTE })], []);
    await open(w, "#/p/prj_a", /alpha/);
    expect(where()).toEqual([]);
    expect(main().getByText("/home/me/alpha")).toBeTruthy();
  });
});
