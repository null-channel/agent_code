// The link transport over a faked Tauri channel: framing and order, batching, closing from
// either side, refused connections and the size limit.

import type { Transport } from "@agentcode/client";
import { describe, expect, it } from "vitest";
import { FakeHost, type FakeLink, installBridge, settle, waitFor } from "./test/fake-host";
import { type LinkEvent, linkConnector, MAX_MESSAGE_BYTES } from "./transport";

function setup() {
  const host = new FakeHost();
  const links: FakeLink[] = [];
  const bridge = installBridge(host, (l) => links.push(l));
  return { host, links, bridge };
}

function collect(t: Transport): string[] {
  const got: string[] = [];
  t.onMessage((m) => got.push(m));
  return got;
}

const msg = (i: number) => JSON.stringify({ jsonrpc: "2.0", id: i, method: "m", params: { i } });

describe("link transport", () => {
  it("opens a link to the target with a channel and carries frames both ways in order", async () => {
    const { host, links } = setup();
    const t = await linkConnector(host, { kind: "ssh", host: "me@lab" })();
    expect(host.callsOf("link_open")[0]?.target).toEqual({ kind: "ssh", host: "me@lab" });
    const link = links[0] as FakeLink;
    expect(link.target).toEqual({ kind: "ssh", host: "me@lab" });

    const atServer = collect(link.server);
    for (let i = 0; i < 50; i++) t.send(msg(i));
    await waitFor(() => atServer.length === 50);
    expect(atServer).toEqual(Array.from({ length: 50 }, (_, i) => msg(i)));
    // Sent in few calls: one in flight, the rest batched behind it.
    const sends = host.callsOf("link_send");
    expect(sends.length).toBeLessThan(5);
    expect(sends.flatMap((s) => s.messages as string[])).toHaveLength(50);

    const atPage = collect(t);
    for (let i = 0; i < 50; i++) link.server.send(msg(100 + i));
    await waitFor(() => atPage.length === 50);
    expect(atPage[0]).toBe(msg(100));
    expect(atPage[49]).toBe(msg(149));
    t.close();
  });

  it("keeps frames that arrive before the first listener", async () => {
    const host = new FakeHost();
    installBridge(host, (l) => l.server.send(msg(1)));
    const t = await linkConnector(host, { kind: "local" })();
    await settle();
    await settle();
    const got = collect(t);
    await waitFor(() => got.length === 1);
    expect(got).toEqual([msg(1)]);
  });

  it("carries large messages unchanged", async () => {
    const { host, links } = setup();
    const t = await linkConnector(host, { kind: "local" })();
    const link = links[0] as FakeLink;
    const text = 'a "quoted" line with é and \\ \n'.repeat(300_000); // about 9 MB
    const big = JSON.stringify({ jsonrpc: "2.0", id: 1, method: "big", params: { text } });
    const atServer = collect(link.server);
    const atPage = collect(t);
    t.send(big);
    link.server.send(big);
    await waitFor(() => atServer.length === 1 && atPage.length === 1);
    expect(atServer[0]).toBe(big);
    expect(atPage[0]).toBe(big);
  });

  it("refuses a message over the protocol's limit without sending it", async () => {
    const { host } = setup();
    const t = await linkConnector(host, { kind: "local" })();
    const huge = JSON.stringify({
      jsonrpc: "2.0",
      id: 1,
      method: "x",
      params: "x".repeat(MAX_MESSAGE_BYTES),
    });
    expect(() => t.send(huge)).toThrow(/limit/);
    // Counted in UTF-8 bytes, not UTF-16 units.
    const wide = "é".repeat(MAX_MESSAGE_BYTES / 2 + 1);
    expect(() => t.send(wide)).toThrow(/limit/);
    expect(host.callsOf("link_send")).toHaveLength(0);
    expect(t.state).toBe("open");
  });

  it("reports the server ending the link once, as a remote close", async () => {
    const { host, links } = setup();
    const t = await linkConnector(host, { kind: "local" })();
    const closes: unknown[] = [];
    t.onClose((info) => closes.push(info));
    (links[0] as FakeLink).server.close("the server stopped");
    await waitFor(() => closes.length === 1);
    expect(closes).toEqual([{ by: "remote", reason: "the server stopped" }]);
    expect(t.state).toBe("closed");
    expect(() => t.send(msg(1))).toThrow();
    await settle();
    expect(closes).toHaveLength(1);
  });

  it("closing sends what was queued, then closes the link", async () => {
    const { host, links, bridge } = setup();
    const t = await linkConnector(host, { kind: "local" })();
    const link = links[0] as FakeLink;
    const atServer = collect(link.server);
    const serverClosed: unknown[] = [];
    link.server.onClose((i) => serverClosed.push(i));
    t.send(msg(1));
    t.send(msg(2));
    t.send(msg(3));
    const closes: unknown[] = [];
    t.onClose((i) => closes.push(i));
    t.close("bye");
    expect(closes).toEqual([{ by: "local", reason: "bye" }]);
    await waitFor(() => serverClosed.length === 1);
    expect(atServer).toEqual([msg(1), msg(2), msg(3)]);
    expect(host.callsOf("link_close")).toEqual([{ id: link.id }]);
    expect(bridge.open.size).toBe(0);
  });

  it("a refused send closes the transport with the shell's reason", async () => {
    const host = new FakeHost();
    installBridge(host, () => {});
    host.on("link_send", () => {
      throw "the connection is closed";
    });
    const t = await linkConnector(host, { kind: "local" })();
    const closes: { reason: string }[] = [];
    t.onClose((i) => closes.push(i));
    t.send(msg(1));
    await waitFor(() => closes.length === 1);
    expect(closes[0]?.reason).toBe("the connection is closed");
  });

  it("a refused message closes the shell's link too, so the server is not left connected", async () => {
    const { host, links, bridge } = setup();
    const t = await linkConnector(host, { kind: "local" })();
    const link = links[0] as FakeLink;
    const serverClosed: unknown[] = [];
    link.server.onClose((i) => serverClosed.push(i));
    const closes: { by: string; reason: string }[] = [];
    t.onClose((i) => closes.push(i));
    t.send("[1, 2]"); // not a JSON-RPC object: the shell refuses the batch
    await waitFor(() => closes.length === 1 && serverClosed.length === 1);
    expect(closes[0]?.reason).toBe("not a JSON-RPC message");
    expect(host.callsOf("link_close")).toEqual([{ id: link.id }]);
    expect(bridge.open.size).toBe(0);
    // Closing the transport afterwards does not close the link a second time.
    t.close();
    await settle();
    expect(host.callsOf("link_close")).toHaveLength(1);
  });

  it("a target that cannot be reached rejects the connect with the shell's reason", async () => {
    const host = new FakeHost();
    host.on("link_open", () => {
      throw "no server is running and the agentcode program was not found";
    });
    await expect(linkConnector(host, { kind: "local" })()).rejects.toThrow(
      "no server is running and the agentcode program was not found",
    );
  });

  it("a close event before link_open answered still closes the transport", async () => {
    const host = new FakeHost();
    host.on("link_open", (args) => {
      const ch = args.onEvent as { onmessage: (e: LinkEvent) => void };
      ch.onmessage({ type: "closed", by: "remote", reason: "gone at once" });
      return 7;
    });
    const t = await linkConnector(host, { kind: "local" })();
    expect(t.state).toBe("closed");
    const closes: unknown[] = [];
    t.onClose((i) => closes.push(i));
    await settle();
    expect(closes).toEqual([{ by: "remote", reason: "gone at once" }]);
  });
});
