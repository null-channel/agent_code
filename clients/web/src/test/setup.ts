// Test setup: unmount after each test, close every app's connection, start each test with
// empty storage and no route, and refuse any real network use.

import { cleanup, configure } from "@testing-library/react";
import { afterEach, beforeEach } from "vitest";
import { disposeAll } from "./render";

// `waitFor` and `findBy*` give up after five seconds instead of one: on a loaded machine a
// render chain that takes a few hundred milliseconds here can take over a second, which
// failed a test once. A passing test is no slower.
configure({ asyncUtilTimeout: 5000 });

// The prompt editor (CodeMirror) measures text through ranges, which jsdom does not lay out:
// give them the empty boxes jsdom gives elements.
if (typeof Range.prototype.getClientRects !== "function") {
  Range.prototype.getClientRects = () => document.createElement("div").getClientRects();
  Range.prototype.getBoundingClientRect = () => new DOMRect(0, 0, 0, 0);
}
// It scrolls the window to keep the caret in view; jsdom only says it cannot.
window.scrollBy = () => {};

beforeEach(() => {
  window.localStorage.clear();
  window.history.replaceState(null, "", window.location.pathname);
  document.documentElement.className = "";
  const refuse = () => {
    throw new Error("tests must not use the network");
  };
  Object.assign(globalThis, { fetch: refuse, WebSocket: refuse });
});

afterEach(() => {
  cleanup();
  disposeAll();
});
