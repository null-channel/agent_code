// The shared components: the virtualised list, dialog, menu, tabs, tooltip, tool-kind
// icons, capability checks and time formatting.

import type { Capabilities } from "@agentcode/protocol";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { Dialog } from "./components/Dialog";
import { Menu } from "./components/Menu";
import { TabPanel, Tabs } from "./components/Tabs";
import { Tooltip } from "./components/Tooltip";
import { VirtualList } from "./components/VirtualList";
import { formatRelativeTime, formatUsage } from "./format";
import { hasCapability, hasScope, supportsPermissionMode } from "./hooks/capabilities";
import { ToolKindIcon, toolKindIcon, toolKindLabel } from "./icons/icons";

describe("VirtualList", () => {
  it("mounts only the rows near the viewport", () => {
    // jsdom has no layout: a 400x100 viewport, rows 20 px high.
    vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(100);
    vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(400);
    vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(20);
    const items = Array.from({ length: 1000 }, (_, i) => `row ${i}`);
    render(
      <VirtualList
        items={items}
        getKey={(x) => x}
        renderItem={(x) => <p>{x}</p>}
        estimateSize={20}
        overscan={2}
        label="Rows"
        initialRect={{ width: 400, height: 100 }}
      />,
    );
    expect(screen.getByText("row 0")).toBeTruthy();
    const shown = screen.getAllByText(/^row \d+$/);
    expect(shown.length).toBeGreaterThan(3);
    expect(shown.length).toBeLessThan(20);
    expect(screen.queryByText("row 999")).toBeNull();
  });

  it("asks for older rows at the start", () => {
    const onReachStart = vi.fn();
    render(
      <VirtualList
        items={["a", "b"]}
        getKey={(x) => x}
        renderItem={(x) => <p>{x}</p>}
        onReachStart={onReachStart}
        initialRect={{ width: 400, height: 100 }}
      />,
    );
    expect(onReachStart).toHaveBeenCalled();
  });
});

function DialogHarness() {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" onClick={() => setOpen(true)}>
        Open
      </button>
      <Dialog open={open} onClose={() => setOpen(false)} title="Hello" description="World">
        <input aria-label="Field" />
      </Dialog>
    </>
  );
}

describe("Dialog", () => {
  it("opens with focus inside, and closes on Escape, returning focus", async () => {
    const user = userEvent.setup();
    render(<DialogHarness />);
    await user.click(screen.getByRole("button", { name: "Open" }));
    const dialog = screen.getByRole("dialog", { name: "Hello" });
    expect(dialog.getAttribute("aria-modal")).toBe("true");
    expect(document.activeElement).toBe(screen.getByLabelText("Field"));
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Open" }));
  });
});

describe("Menu", () => {
  it("opens, moves with arrow keys and selects", async () => {
    const user = userEvent.setup();
    const picked = vi.fn();
    render(
      <Menu
        label="Actions"
        items={[
          { id: "a", label: "First", onSelect: () => picked("a") },
          "separator",
          { id: "b", label: "Second", onSelect: () => picked("b") },
        ]}
      />,
    );
    await user.click(screen.getByRole("button", { name: "Actions" }));
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "First" }));
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(screen.getByRole("menuitem", { name: "Second" }));
    await user.keyboard("{Enter}");
    expect(picked).toHaveBeenCalledWith("b");
    expect(screen.queryByRole("menu")).toBeNull();
  });
});

function TabsHarness() {
  const [tab, setTab] = useState("one");
  return (
    <>
      <Tabs
        label="Views"
        idBase="t"
        selected={tab}
        onSelect={setTab}
        tabs={[
          { id: "one", label: "One" },
          { id: "two", label: "Two" },
        ]}
      />
      <TabPanel idBase="t" id={tab}>
        Panel {tab}
      </TabPanel>
    </>
  );
}

describe("Tabs", () => {
  it("selects with clicks and arrow keys", async () => {
    const user = userEvent.setup();
    render(<TabsHarness />);
    expect(screen.getByRole("tabpanel").textContent).toBe("Panel one");
    await user.click(screen.getByRole("tab", { name: "Two" }));
    expect(screen.getByRole("tab", { name: "Two" }).getAttribute("aria-selected")).toBe("true");
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tabpanel").textContent).toBe("Panel one");
  });
});

describe("Tooltip", () => {
  it("describes its control while focused", async () => {
    const user = userEvent.setup();
    render(
      <Tooltip text="More about it">
        <button type="button">Thing</button>
      </Tooltip>,
    );
    const tip = screen.getByRole("tooltip", { hidden: true });
    expect(tip.hidden).toBe(true);
    await user.tab();
    expect(tip.hidden).toBe(false);
    expect(screen.getByRole("button", { name: "Thing" }).getAttribute("aria-describedby")).toBe(
      tip.id,
    );
  });
});

describe("tool kinds", () => {
  it("has an icon and label per kind, and a fallback for unknown kinds", () => {
    expect(toolKindIcon("execute")).toBe("execute");
    expect(toolKindIcon("a_kind_from_the_future")).toBe("tool");
    expect(toolKindLabel("execute")).toBe("Run");
    expect(toolKindLabel("a_kind_from_the_future")).toBe("a_kind_from_the_future");
    const { container } = render(<ToolKindIcon kind="edit" />);
    expect(container.querySelector('svg[data-tool-kind="edit"]')).not.toBeNull();
  });
});

describe("capabilities", () => {
  const caps = {
    steer: true,
    fork: false,
    reasoning: "none",
    rewind: "conversation",
    usage: "some_future_level",
    permission_modes: ["ask", "plan"],
    commands: [],
  } as unknown as Capabilities;

  it("reads booleans, levels and lists", () => {
    expect(hasCapability(caps, "steer")).toBe(true);
    expect(hasCapability(caps, "fork")).toBe(false);
    expect(hasCapability(caps, "reasoning")).toBe(false);
    expect(hasCapability(caps, "rewind")).toBe(true);
    expect(hasCapability(caps, "usage")).toBe(true);
    expect(hasCapability(caps, "commands")).toBe(false);
    expect(hasCapability(null, "steer")).toBe(false);
    expect(supportsPermissionMode(caps, "plan")).toBe(true);
    expect(supportsPermissionMode(caps, "full_access")).toBe(false);
    expect(hasScope(["read"], "operate")).toBe(false);
  });
});

describe("formatting", () => {
  it("formats relative times", () => {
    const now = Date.parse("2026-12-03T12:00:00Z");
    expect(formatRelativeTime("2026-12-03T11:59:50Z", now)).toBe("just now");
    expect(formatRelativeTime("2026-12-03T11:55:00Z", now)).toBe("5m ago");
    expect(formatRelativeTime("2026-12-03T09:00:00Z", now)).toBe("3h ago");
    expect(formatRelativeTime("2026-12-01T12:00:00Z", now)).toBe("2d ago");
    expect(formatRelativeTime("not a time", now)).toBe("—");
  });

  it("shows a dash, never zero, for numbers not reported", () => {
    const v = formatUsage({}, 2);
    expect(v.tokens).toBe("—");
    expect(v.cost).toBe("—");
    expect(v.turns).toBe("2 turns, — tool calls");
  });
});
