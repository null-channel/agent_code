// The notice for a local server an older version of the app left running: shown only when
// the shell reports one, restarted on request, and put away with "Later".

import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { desktop, INFO, start, stop } from "./test/desktop";

afterEach(stop);

const NOTICE = "Server from an older version";

describe("the notice for a server from an older version", () => {
  it("is not shown when the shell reports none", async () => {
    const d = desktop();
    await start(d);
    await waitFor(() => expect(d.host.callsOf("local_server_outdated").length).toBeGreaterThan(0));
    expect(screen.queryByRole("region", { name: NOTICE })).toBeNull();
  });

  it("says how many sessions a restart interrupts, and restarts on request", async () => {
    const d = desktop(INFO, { outdated: { busy: 2 } });
    await start(d);
    const notice = await screen.findByRole("region", { name: NOTICE });
    expect(notice.textContent).toContain("from an older version of the app");
    expect(notice.textContent).toContain("interrupts 2 sessions at work");
    fireEvent.click(screen.getByRole("button", { name: "Restart server" }));
    await waitFor(() => expect(screen.queryByRole("region", { name: NOTICE })).toBeNull());
    expect(d.host.callsOf("local_server_restart")).toHaveLength(1);
  });

  it("keeps the notice and says why when the restart fails", async () => {
    const d = desktop(INFO, { outdated: { busy: 1 }, restartFails: "it did not stop" });
    await start(d);
    const notice = await screen.findByRole("region", { name: NOTICE });
    expect(notice.textContent).toContain("interrupts 1 session at work");
    fireEvent.click(screen.getByRole("button", { name: "Restart server" }));
    expect((await screen.findByRole("alert")).textContent).toContain("it did not stop");
    expect(screen.getByRole("region", { name: NOTICE })).toBeTruthy();
  });

  it("is put away with Later", async () => {
    const d = desktop(INFO, { outdated: { busy: 1 } });
    await start(d);
    await screen.findByRole("region", { name: NOTICE });
    fireEvent.click(screen.getByRole("button", { name: "Later" }));
    expect(screen.queryByRole("region", { name: NOTICE })).toBeNull();
    expect(d.host.callsOf("local_server_restart")).toHaveLength(0);
  });
});
