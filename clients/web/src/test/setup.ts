// Test setup: unmount after each test, close every app's connection, start each test with
// empty storage and no route, and refuse any real network use.

import { cleanup, configure } from "@testing-library/react";
import { afterEach, beforeEach } from "vitest";
import { disposeAll } from "./render";

// `waitFor` and `findBy*` give up after five seconds instead of one: on a loaded machine a
// render chain that takes a few hundred milliseconds here can take over a second, which
// failed a test once. A passing test is no slower.
configure({ asyncUtilTimeout: 5000 });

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
