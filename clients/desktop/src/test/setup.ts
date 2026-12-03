// Test setup: unmount after each test, start each test with no route, and refuse any real
// network use.

import { cleanup } from "@testing-library/react";
import { afterEach, beforeEach } from "vitest";

beforeEach(() => {
  window.localStorage.clear();
  window.history.replaceState(null, "", window.location.pathname);
  const refuse = () => {
    throw new Error("tests must not use the network");
  };
  Object.assign(globalThis, { fetch: refuse, WebSocket: refuse });
});

afterEach(() => {
  cleanup();
});
