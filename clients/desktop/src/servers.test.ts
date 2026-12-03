import { describe, expect, it } from "vitest";
import {
  checkSshDestination,
  desktopConnectorFor,
  isShellUrl,
  LOCAL_URL,
  linkTargetFor,
  parseAddress,
  sshUrl,
} from "./servers";
import { FakeHost, installBridge } from "./test/fake-host";

describe("desktop server addresses", () => {
  it("maps every address to a shell target, WebSocket servers included", () => {
    expect(linkTargetFor(LOCAL_URL)).toEqual({ kind: "local" });
    expect(linkTargetFor("ssh://me@lab")).toEqual({ kind: "ssh", host: "me@lab" });
    expect(linkTargetFor("ws://127.0.0.1:7433/ws")).toEqual({
      kind: "web_socket",
      url: "ws://127.0.0.1:7433/ws",
    });
    expect(linkTargetFor("wss://devbox/ws")).toEqual({
      kind: "web_socket",
      url: "wss://devbox/ws",
    });
    // Only local and ssh need no token.
    expect(isShellUrl("ssh://lab")).toBe(true);
    expect(isShellUrl("wss://lab/ws")).toBe(false);
  });

  it("checks ssh destinations as the shell does", () => {
    expect(checkSshDestination("  me@lab ")).toBe("me@lab");
    expect(sshUrl("lab_alias")).toBe("ssh://lab_alias");
    for (const bad of ["", "-oProxyCommand=sh", "a b", "a\tb", "a/b", "x".repeat(256)]) {
      expect(checkSshDestination(bad), bad).toBeNull();
      expect(sshUrl(bad)).toBeNull();
    }
  });

  it("reads typed ssh and local addresses for the web app's server dialog", () => {
    expect(parseAddress(" ssh://me@lab ")).toBe("ssh://me@lab");
    expect(parseAddress("ssh me@lab")).toBe("ssh://me@lab");
    expect(parseAddress(LOCAL_URL)).toBe(LOCAL_URL);
    // Not ours: the web app reads these as WebSocket addresses, or refuses them.
    expect(parseAddress("devbox:7433")).toBeNull();
    expect(parseAddress("wss://devbox/ws")).toBeNull();
    for (const bad of ["ssh://", "ssh://-oProxyCommand=sh", "ssh://a b", "ssh://a/b"]) {
      expect(parseAddress(bad), bad).toBeNull();
    }
  });

  it("opens every connection through the shell: the page opens no socket itself", async () => {
    const host = new FakeHost();
    const targets: unknown[] = [];
    installBridge(host, (l) => targets.push(l.target));
    const sockets: string[] = [];
    const original = globalThis.WebSocket;
    globalThis.WebSocket = class {
      constructor(url: string) {
        sockets.push(url);
      }
    } as unknown as typeof WebSocket;
    try {
      const connectorFor = desktopConnectorFor(host);
      await connectorFor(LOCAL_URL)();
      await connectorFor("ssh://lab")();
      await connectorFor("wss://devbox:7433/ws")();
    } finally {
      globalThis.WebSocket = original;
    }
    expect(targets).toEqual([
      { kind: "local" },
      { kind: "ssh", host: "lab" },
      { kind: "web_socket", url: "wss://devbox:7433/ws" },
    ]);
    expect(sockets).toEqual([]);
  });

  it("opens a WebSocket link only once the saved list has reached the shell", async () => {
    const host = new FakeHost();
    const targets: unknown[] = [];
    installBridge(host, (l) => targets.push(l.target));
    let release = () => {};
    const saved = new Promise<void>((resolve) => {
      release = resolve;
    });
    const connectorFor = desktopConnectorFor(host, () => saved);
    const opening = connectorFor("ws://lab/ws")();
    await connectorFor(LOCAL_URL)();
    await new Promise((r) => setTimeout(r, 10));
    // This computer did not wait; the WebSocket server does.
    expect(targets).toEqual([{ kind: "local" }]);
    release();
    await opening;
    expect(targets).toEqual([{ kind: "local" }, { kind: "web_socket", url: "ws://lab/ws" }]);
  });
});
