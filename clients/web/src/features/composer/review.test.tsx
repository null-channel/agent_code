// Review follow-ups: a stale file match is never picked, a file dragged over the composer
// never replaces the app, what was sent leaves the draft while what was added during the
// call stays, an answered card stays disabled until the server reports it resolved, and the
// focus goes back to the prompt when the card holding it closes.

import { createEvent, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { boxText } from "../../common/editor/testing";
import {
  BARE_CAPS,
  openSession,
  permissionRequest,
  resetComposerState,
  runningTurn,
  toolCall,
} from "./test-session";

beforeEach(resetComposerState);

function pngFile(name: string): File {
  return new File([new Uint8Array([137, 80, 78, 71])], name, { type: "image/png" });
}

describe("the composer, after review", () => {
  it("does not pick the previous query's match while a new search is out", async () => {
    const s = await openSession({
      handler: (req) => {
        if (req.method === "fs/search") {
          const q = (req.params as { query: string }).query;
          if (q === "mai") return { matches: [{ path: "src/main.rs" }], truncated: false };
          return undefined; // still searching
        }
        return { turn_id: "trn_0001" };
      },
    });
    const user = userEvent.setup();
    const box = await screen.findByLabelText<HTMLElement>("Prompt");
    await user.click(box);
    await user.keyboard("@mai");
    await screen.findByRole("option", { name: "@src/main.rs" });
    await user.keyboard("zzz");
    expect(screen.queryByRole("listbox", { name: "Files" })).toBeNull();
    await user.keyboard("{Tab}");
    expect(boxText(box)).toBe("@maizzz");
    expect(s.calls("turn/start")).toHaveLength(0);
  });

  it("takes a file dragged over it even when the agent accepts no images, and says why", async () => {
    await openSession({ caps: BARE_CAPS });
    const composer = await screen.findByTestId("composer");
    const file = pngFile("a.png");
    const data = { dataTransfer: { types: ["Files"], files: [file] } };
    const over = createEvent.dragOver(composer, data);
    fireEvent(composer, over);
    // Without this the browser would open the file in place of the app.
    expect(over.defaultPrevented).toBe(true);
    expect(composer.dataset.dragging).toBeUndefined();
    const drop = createEvent.drop(composer, data);
    fireEvent(composer, drop);
    expect(drop.defaultPrevented).toBe(true);
    expect(await screen.findByText("This agent does not accept images.")).toBeTruthy();
  });

  it("clears what was sent and keeps an image added while the call was out", async () => {
    const s = await openSession({
      // Silent: answered by hand below.
      handler: (req) => (req.method === "turn/start" ? undefined : {}),
    });
    const user = userEvent.setup();
    const box = await screen.findByLabelText<HTMLElement>("Prompt");
    await user.click(box);
    await user.keyboard("first{Enter}");
    await waitFor(() => expect(s.calls("turn/start")).toHaveLength(1));
    fireEvent.paste(box, { clipboardData: { files: [pngFile("later.png")], getData: () => "" } });
    await screen.findByText("later.png");
    expect(boxText(box)).toBe("");
    expect(within(screen.getByTestId("timeline")).getByText("first")).toBeTruthy();
    const start = s.server.requests("turn/start")[0];
    s.server.send({ jsonrpc: "2.0", id: start?.id, result: { turn_id: "trn_0001" } });
    await waitFor(() => expect(boxText(box)).toBe(""));
    const list = screen.getByRole("list", { name: "Attachments" });
    expect(within(list).getByText("later.png")).toBeTruthy();
  });
});

describe("request cards, after review", () => {
  it("stay disabled once answered, and hand the focus to the prompt when they close", async () => {
    const s = await openSession({
      turns: [runningTurn()],
      inFlight: [toolCall()],
      requests: [permissionRequest()],
      handler: () => ({ request: { id: "x" } }),
    });
    const user = userEvent.setup();
    const card = await screen.findByRole("region", { name: "Permission request" });
    const allow = within(card).getByRole("button", { name: "Allow once" });
    await user.click(allow);
    await waitFor(() => expect(s.calls("request/respond")).toHaveLength(1));
    // Answered: no second answer before the server reports the outcome.
    expect(within(card).getByText("Sending response…")).toBeTruthy();
    expect(screen.queryByText("Working…")).toBeNull();
    expect(allow).toHaveProperty("disabled", true);
    // A browser drops the focus from a disabled button.
    (document.activeElement as HTMLElement | null)?.blur();
    s.event("request.resolved", {
      request: {
        ...permissionRequest(),
        status: "resolved",
        resolution: { type: "option", option_id: "allow" },
      },
    });
    await waitFor(() =>
      expect(screen.queryByRole("region", { name: /Permission request/ })).toBeNull(),
    );
    await waitFor(() => expect(document.activeElement).toBe(screen.getByLabelText("Prompt")));
  });

  it("hand the focus to the prompt when a closed card is closed", async () => {
    const s = await openSession({
      turns: [runningTurn()],
      inFlight: [toolCall()],
      requests: [permissionRequest()],
    });
    const user = userEvent.setup();
    await screen.findByRole("region", { name: "Permission request" });
    s.event("request.resolved", {
      request: { ...permissionRequest(), status: "expired" },
    });
    const done = await screen.findByRole("region", { name: "Permission request, no longer open" });
    await user.click(within(done).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(document.activeElement).toBe(screen.getByLabelText("Prompt")));
  });
});
