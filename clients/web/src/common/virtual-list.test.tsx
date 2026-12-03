// The shared virtualised list: a viewport without a height, reporting and going to the end,
// keeping the place on a measured row when rows are added above, and measurements kept
// across updates. jsdom has no layout, so each test gives it one: a 300 px viewport, and
// rows as tall as their `data-h`.

import { act, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { createRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useStableKeys, VirtualList, type VirtualListHandle } from "./components/VirtualList";

interface Row {
  readonly id: string;
  readonly h: number;
}

const VIEWPORT = 300;

function layout(viewport = VIEWPORT) {
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(function (
    this: HTMLElement,
  ) {
    return this.getAttribute("aria-label") === "List" ? viewport : 0;
  });
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(600);
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockImplementation(function (
    this: HTMLElement,
  ) {
    const h = this.querySelector("[data-h]")?.getAttribute("data-h");
    return h === null || h === undefined ? 0 : Number(h);
  });
  vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockImplementation(function (
    this: HTMLElement,
  ) {
    const inner = this.firstElementChild;
    const h = inner instanceof HTMLElement ? Number.parseFloat(inner.style.height || "0") : 0;
    return Math.max(h, viewport);
  });
  const proto = Element.prototype as unknown as Record<string, unknown>;
  proto.scrollTo = function (this: HTMLElement, opts: ScrollToOptions | number, y?: number) {
    const top = typeof opts === "number" ? (y ?? 0) : (opts.top ?? this.scrollTop);
    const next = Math.min(Math.max(0, top), Math.max(0, this.scrollHeight - this.clientHeight));
    if (next === this.scrollTop) return;
    this.scrollTop = next;
    this.dispatchEvent(new Event("scroll"));
  };
}

afterEach(() => {
  delete (Element.prototype as unknown as Record<string, unknown>).scrollTo;
});

function rows(prefix: string, n: number, h = (i: number) => 30 + (i % 4) * 25): Row[] {
  return Array.from({ length: n }, (_, i) => ({ id: `${prefix}${i}`, h: h(i) }));
}

function List(props: {
  items: readonly Row[];
  follow?: boolean;
  onAtEndChange?: (v: boolean) => void;
  handle?: React.Ref<VirtualListHandle>;
  pinnedStart?: number;
  flatLimit?: number;
}) {
  return (
    <VirtualList
      items={props.items}
      getKey={(r) => r.id}
      renderItem={(r) => (
        <div data-h={r.h} data-row={r.id}>
          {r.id}
        </div>
      )}
      estimateSize={50}
      label="List"
      follow={props.follow ?? false}
      overscan={2}
      {...(props.onAtEndChange !== undefined ? { onAtEndChange: props.onAtEndChange } : {})}
      {...(props.handle !== undefined ? { handleRef: props.handle } : {})}
      {...(props.pinnedStart !== undefined ? { pinnedStart: props.pinnedStart } : {})}
      {...(props.flatLimit !== undefined ? { flatLimit: props.flatLimit } : {})}
    />
  );
}

function viewport(): HTMLElement {
  return screen.getByRole("region", { name: "List" });
}

function scrollTo(el: HTMLElement, top: number) {
  el.scrollTop = top;
  fireEvent.scroll(el);
}

/** Where a row sits on screen: its offset in the list minus the scroll position. */
function onScreen(id: string): number {
  const row = document.querySelector(`[data-row="${id}"]`)?.parentElement;
  const m = /translateY\((-?[\d.]+)px\)/.exec(row?.style.transform ?? "");
  if (m === null) throw new Error(`row ${id} is not mounted`);
  return Number(m[1]) - viewport().scrollTop;
}

describe("VirtualList", () => {
  it("shows the newest rows plainly, with pinned ones, when the viewport has no height", () => {
    // No layout at all: every height is 0.
    render(<List items={rows("r", 500)} pinnedStart={1} flatLimit={20} />);
    const el = viewport();
    expect(el.hasAttribute("data-virtual")).toBe(false);
    const shown = Array.from(el.querySelectorAll("[data-row]"), (e) => e.textContent);
    expect(shown).toHaveLength(21);
    expect(shown[0]).toBe("r0");
    expect(shown[1]).toBe("r480");
    expect(shown.at(-1)).toBe("r499");
  });

  it("follows the end, reports leaving and reaching it, and scrolls there on request", async () => {
    layout();
    const handle = createRef<VirtualListHandle>();
    const changes: boolean[] = [];
    const { rerender } = render(
      <List items={rows("r", 100)} follow handle={handle} onAtEndChange={(v) => changes.push(v)} />,
    );
    const el = viewport();
    expect(el.hasAttribute("data-virtual")).toBe(true);
    await vi.waitFor(() => expect(screen.getByText("r99")).toBeTruthy());
    expect(handle.current?.isAtEnd()).toBe(true);
    expect(changes).toEqual([true]);

    await act(async () => scrollTo(el, 200));
    expect(changes).toEqual([true, false]);
    expect(handle.current?.isAtEnd()).toBe(false);
    // Scrolled up: new rows do not move the view.
    rerender(
      <List items={rows("r", 110)} follow handle={handle} onAtEndChange={(v) => changes.push(v)} />,
    );
    expect(el.scrollTop).toBe(200);

    await act(async () => handle.current?.scrollToEnd());
    await vi.waitFor(() => expect(screen.getByText("r109")).toBeTruthy());
    expect(changes.at(-1)).toBe(true);
    expect(handle.current?.isAtEnd()).toBe(true);
    // Following again.
    rerender(
      <List items={rows("r", 115)} follow handle={handle} onAtEndChange={(v) => changes.push(v)} />,
    );
    await vi.waitFor(() => expect(screen.getByText("r114")).toBeTruthy());
    expect(el.scrollHeight - el.scrollTop - el.clientHeight).toBeLessThan(48);
  });

  it("keeps the row being read in place when rows of other heights are added above", async () => {
    layout();
    const now = rows("n", 40);
    const { rerender } = render(<List items={now} />);
    const el = viewport();
    await act(async () => scrollTo(el, 400));
    await act(async () => scrollTo(el, 400));
    const reading = document
      .querySelector<HTMLElement>("[data-row]")
      ?.getAttribute("data-row") as string;
    // A row fully in view, measured.
    const id = Array.from(document.querySelectorAll("[data-row]"))
      .map((e) => e.getAttribute("data-row") as string)
      .find((r) => onScreen(r) >= 0) as string;
    expect(reading).toBeTruthy();
    const before = onScreen(id);

    // Ten taller rows arrive above (estimated at 50, measured at 120).
    const older = rows("o", 10, () => 120);
    await act(async () => rerender(<List items={[...older, ...now]} />));
    expect(onScreen(id)).toBe(before);
    // Once those rows are measured (scrolling up to them), the row still has not moved.
    await act(async () => scrollTo(el, el.scrollTop));
    expect(onScreen(id)).toBe(before);
  });

  it("keeps the function it gives the virtualiser while the keys are the same", () => {
    const getKey = (r: Row) => r.id;
    const a = rows("r", 5);
    const { result, rerender } = renderHook(({ items }) => useStableKeys(items, getKey), {
      initialProps: { items: a },
    });
    const first = result.current;
    // A new array with the same keys (a row's content changed): the same function.
    rerender({ items: a.map((r) => ({ ...r, h: r.h + 1 })) });
    expect(result.current).toBe(first);
    rerender({ items: [...a, { id: "r5", h: 10 }] });
    expect(result.current).not.toBe(first);
    expect(result.current(5)).toBe("r5");
  });
});
