// Where the sidebar is: on the right unless a person chose the left, and only that choice is
// stored.

import { describe, expect, it } from "vitest";
import { DEFAULT_SIDEBAR_SIDE, LayoutStore, SIDEBAR_SIDE_KEY } from "./layout";

describe("the layout store", () => {
  it("has the sidebar on the right until a side is chosen, and stores only the left", () => {
    const storage = window.localStorage;
    const store = new LayoutStore(storage);
    expect(DEFAULT_SIDEBAR_SIDE).toBe("right");
    expect(store.getSnapshot().sidebar).toBe("right");
    let seen = 0;
    const off = store.subscribe(() => {
      seen += 1;
    });
    store.setSidebar("left");
    expect(store.getSnapshot().sidebar).toBe("left");
    expect(storage.getItem(SIDEBAR_SIDE_KEY)).toBe("left");
    expect(seen).toBe(1);
    // A new page reads the choice back.
    expect(new LayoutStore(storage).getSnapshot().sidebar).toBe("left");
    store.setSidebar("right");
    expect(storage.getItem(SIDEBAR_SIDE_KEY)).toBeNull();
    off();
  });

  it("takes anything else in the storage, or no storage, for the default", () => {
    window.localStorage.setItem(SIDEBAR_SIDE_KEY, "top");
    expect(new LayoutStore(window.localStorage).getSnapshot().sidebar).toBe("right");
    const store = new LayoutStore(null);
    store.setSidebar("left");
    expect(store.getSnapshot().sidebar).toBe("left");
  });
});
