// Relative times stay true while they are shown.

import { act, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { RelativeTime } from "./components/RelativeTime";
import { NOW_TICK } from "./hooks/now";

afterEach(() => {
  vi.useRealTimers();
});

describe("RelativeTime", () => {
  it("moves on as time passes, with the full time on hover", () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "Date"] });
    vi.setSystemTime(Date.parse("2026-12-03T12:00:00.000Z"));
    render(<RelativeTime ts="2026-12-03T11:59:50.000Z" />);
    const time = screen.getByText("just now");
    expect(time.getAttribute("dateTime")).toBe("2026-12-03T11:59:50.000Z");
    expect(time.getAttribute("title")).not.toBeNull();
    act(() => {
      vi.advanceTimersByTime(4 * NOW_TICK);
    });
    expect(time.textContent).toBe("2m ago");
    act(() => {
      vi.advanceTimersByTime(120 * NOW_TICK);
    });
    expect(time.textContent).toBe("1h ago");
  });
});
