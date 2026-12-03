import { type Connector, createMemoryPair } from "@agentcode/client";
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
  it("maps local and ssh addresses to shell targets and leaves WebSocket to the page", () => {
    expect(linkTargetFor(LOCAL_URL)).toEqual({ kind: "local" });
    expect(linkTargetFor("ssh://me@lab")).toEqual({ kind: "ssh", host: "me@lab" });
    expect(linkTargetFor("ws://127.0.0.1:7433/ws")).toBeNull();
    expect(linkTargetFor("wss://devbox/ws")).toBeNull();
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

  it("opens shell links for local and ssh, and the WebSocket connector otherwise", async () => {
    const host = new FakeHost();
    const targets: unknown[] = [];
    installBridge(host, (l) => targets.push(l.target));
    const wsUrls: string[] = [];
    const ws = (url: string): Connector => {
      wsUrls.push(url);
      return () => Promise.resolve(createMemoryPair().client);
    };
    const connectorFor = desktopConnectorFor(host, ws);
    await connectorFor(LOCAL_URL)();
    await connectorFor("ssh://lab")();
    await connectorFor("wss://devbox:7433/ws")();
    expect(targets).toEqual([{ kind: "local" }, { kind: "ssh", host: "lab" }]);
    expect(wsUrls).toEqual(["wss://devbox:7433/ws"]);
  });
});
