// Test setup: unmount after each test, close every app's connection, start each test with
// empty storage and no route, and refuse any real network use.

import { cleanup } from "@testing-library/react";
import { afterEach, beforeEach } from "vitest";
import { disposeAll } from "./render";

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
