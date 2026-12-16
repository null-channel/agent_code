// The extension points: the registry's rules, the placeholders in this build, and a feature
// adding a route, a settings page, a sidebar action, a session tab and a global component
// without touching shared files.

import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { FakeServer } from "../test/fake-server";
import { renderApp, savedServer } from "../test/render";
import { buildRegistry, loadRegistry } from "./registry";
import { defineFeature, type Feature, type SessionFeatureProps } from "./types";

const A = () => null;
const B = () => null;

function mod(feature: Feature) {
  return { feature };
}

describe("buildRegistry", () => {
  it("skips a feature whose id is not its directory", () => {
    const warn = vi.fn();
    const r = buildRegistry({ "../features/x/index.ts": mod({ id: "y" }) }, warn);
    expect(r.features).toEqual([]);
    expect(warn).toHaveBeenCalledWith(expect.stringContaining('must equal its directory name "x"'));
  });

  it("gives each slot to its owner", () => {
    const warn = vi.fn();
    const r = buildRegistry(
      {
        "../features/aaa/index.ts": mod({ id: "aaa", session: { timeline: A, composer: A } }),
        "../features/timeline/index.ts": mod({ id: "timeline", session: { timeline: B } }),
        "../features/zzz/index.ts": mod({ id: "zzz", session: { composer: B } }),
      },
      warn,
    );
    expect(r.slots.timeline).toBe(B);
    // No owner present: the first by directory name keeps it.
    expect(r.slots.composer).toBe(A);
    expect(warn).toHaveBeenCalledTimes(2);
  });

  it("drops reserved and duplicate routes and duplicate ids, and orders by `order`", () => {
    const warn = vi.fn();
    const r = buildRegistry(
      {
        "../features/a/index.ts": mod({
          id: "a",
          routes: [
            { path: "usage", title: "Usage", component: A },
            { path: "/s/x", title: "Bad", component: A },
            { path: "/settings/x", title: "Bad", component: A },
          ],
          settings: [
            { id: "p2", title: "Two", order: 50, component: A },
            { id: "p1", title: "One", order: 40, component: A },
          ],
          sidebar: [{ id: "x", label: "X", to: "/usage" }],
        }),
        "../features/b/index.ts": mod({
          id: "b",
          routes: [{ path: "/usage", title: "Again", component: B }],
          sidebar: [{ id: "x", label: "X again", to: "/usage" }],
        }),
      },
      warn,
    );
    expect(r.routes.map((x) => [x.path, x.title])).toEqual([["/usage", "Usage"]]);
    expect(r.settings.map((p) => p.id)).toEqual(["p1", "p2"]);
    expect(r.sidebar.map((s) => s.label)).toEqual(["X"]);
    expect(warn).toHaveBeenCalledTimes(4);
  });

  it("finds the feature directories of this build", () => {
    const r = loadRegistry();
    expect(r.features.map((f) => f.id)).toEqual([
      "composer",
      "projects",
      "review",
      "timeline",
      "workflows",
    ]);
    expect(r.slots.timeline).toBeDefined();
    expect(r.slots.composer).toBeDefined();
    expect(r.slots.requests).toBeDefined();
  });
});

function Tab({ session, capabilities }: SessionFeatureProps) {
  return (
    <p>
      Tab for {session.id}, fork: {String(capabilities.fork)}
    </p>
  );
}

describe("a feature's contributions in the frame", () => {
  const feature = defineFeature({
    id: "demo",
    routes: [
      {
        path: "/demo/:name",
        title: "Demo",
        component: ({ params, connection }) => (
          <p>
            Demo route {params.name} {connection === null ? "offline" : "online"}
          </p>
        ),
      },
    ],
    settings: [{ id: "demo", title: "Demo settings", component: () => <p>Demo settings body</p> }],
    sidebar: [
      { id: "demo-link", label: "Demo link", to: "/demo/one" },
      {
        id: "demo-dialog",
        label: "Demo dialog",
        dialog: ({ close }) => (
          <button type="button" onClick={close}>
            Close demo
          </button>
        ),
      },
    ],
    session: { tabs: [{ id: "demo", label: "Demo tab", component: Tab }] },
    global: [({ openSessionId }) => <p data-testid="global">open: {openSessionId ?? "none"}</p>],
  });

  function server(): FakeServer {
    const s = new FakeServer();
    s.handler = (req) => {
      if (req.method === "project/list") return { projects: [] };
      if (req.method === "agent/list") return { agents: [] };
      if (req.method === "session/list") return { items: [] };
      return {};
    };
    return s;
  }

  it("mounts routes, settings pages, sidebar actions and global components", async () => {
    const user = userEvent.setup();
    const registry = buildRegistry({ "../features/demo/index.ts": mod(feature) });
    renderApp({ connectorFor: server().connectorFor, saved: [savedServer()], registry });

    expect(screen.getByTestId("global").textContent).toBe("open: none");
    const sidebar = within(screen.getByTestId("sidebar"));
    await user.click(sidebar.getByRole("link", { name: "Demo link" }));
    expect(await screen.findByText("Demo route one online")).toBeTruthy();
    await waitFor(() => expect(document.title).toBe("Demo · agentcode"));

    await user.click(sidebar.getByRole("button", { name: "Demo dialog" }));
    await user.click(screen.getByRole("button", { name: "Close demo" }));
    expect(screen.queryByRole("button", { name: "Close demo" })).toBeNull();

    window.location.hash = "#/settings/demo";
    expect(await screen.findByText("Demo settings body")).toBeTruthy();
    // The frame's own pages stay first.
    const nav = screen.getByRole("navigation", { name: "Settings" });
    expect(
      within(nav)
        .getAllByRole("link")
        .map((a) => a.textContent),
    ).toEqual(["Connection", "Appearance", "Keyboard", "Demo settings"]);

    window.location.hash = "#/nowhere";
    expect(await screen.findByText("Not found")).toBeTruthy();
  });
});

function Broken(): never {
  throw new Error("feature bug");
}

describe("a feature that throws", () => {
  function server(): FakeServer {
    const s = new FakeServer();
    s.handler = (req) => {
      if (req.method === "project/list") return { projects: [] };
      if (req.method === "agent/list") return { agents: [] };
      if (req.method === "session/list") return { items: [] };
      return {};
    };
    return s;
  }

  it("fails in its own place and leaves the frame working", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    const user = userEvent.setup();
    const registry = buildRegistry({
      "../features/bad/index.ts": mod(
        defineFeature({
          id: "bad",
          routes: [{ path: "/bad", title: "Bad", component: Broken }],
          global: [Broken],
          sidebar: [{ id: "bad-link", label: "Bad link", to: "/bad" }],
        }),
      ),
    });
    renderApp({ connectorFor: server().connectorFor, saved: [savedServer()], registry });

    const sidebar = within(screen.getByTestId("sidebar"));
    await user.click(sidebar.getByRole("link", { name: "Bad link" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("This page failed.");
    expect(alert.textContent).toContain("feature bug");
    // The rest of the frame still works: navigating away recovers the main area.
    await user.click(sidebar.getByRole("link", { name: "Settings" }));
    expect(await screen.findByRole("heading", { name: "Connection" })).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(error).toHaveBeenCalled();
    error.mockRestore();
  });
});
