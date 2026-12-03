import { describe, expect, it } from "vitest";
import { settle } from "../test/replay-server.js";
import { createMemoryPair } from "./memory.js";
import type { CloseInfo } from "./transport.js";
import { type WebSocketLike, webSocketConnector } from "./websocket.js";

/** A stand-in for the browser's WebSocket; no network. */
class FakeSocket implements WebSocketLike {
  static last: FakeSocket | undefined;
  readyState = 0;
  sent: string[] = [];
  closedWith: [number | undefined, string | undefined] | undefined;
  onopen: ((ev: unknown) => void) | null = null;
  onmessage: ((ev: { readonly data: unknown }) => void) | null = null;
  onclose: ((ev: { readonly code: number; readonly reason: string }) => void) | null = null;
  onerror: ((ev: unknown) => void) | null = null;

  constructor(readonly url: string) {
    FakeSocket.last = this;
  }
  send(data: string): void {
    this.sent.push(data);
  }
  close(code?: number, reason?: string): void {
    this.closedWith = [code, reason];
    this.readyState = 3;
  }
  open(): void {
    this.readyState = 1;
    this.onopen?.({});
  }
  remoteClose(code: number, reason: string): void {
    this.readyState = 3;
    this.onclose?.({ code, reason });
  }
}

describe("memory transport", () => {
  it("delivers frames in order, buffers until a listener is added, and closes both ends", async () => {
    const { client, server } = createMemoryPair();
    client.send("one");
    client.send("two");
    await settle();
    const got: string[] = [];
    server.onMessage((t) => got.push(t));
    await settle();
    expect(got).toEqual(["one", "two"]);
    const closes: CloseInfo[] = [];
    client.onClose((c) => closes.push(c));
    server.close("bye");
    await settle();
    expect(client.state).toBe("closed");
    expect(closes).toEqual([{ by: "remote", reason: "bye" }]);
    expect(() => client.send("x")).toThrow();
  });
});

describe("WebSocket transport", () => {
  it("opens, sends one message per text frame, drops binary frames, and reports the close", async () => {
    const connect = webSocketConnector("ws://host/ws", {
      WebSocket: FakeSocket as unknown as new (url: string) => WebSocketLike,
    });
    const pending = connect();
    const socket = FakeSocket.last as FakeSocket;
    expect(socket.url).toBe("ws://host/ws");
    socket.open();
    const t = await pending;
    expect(t.state).toBe("open");
    t.send('{"jsonrpc":"2.0","id":1,"method":"ping"}');
    expect(socket.sent).toEqual(['{"jsonrpc":"2.0","id":1,"method":"ping"}']);
    const got: string[] = [];
    t.onMessage((m) => got.push(m));
    socket.onmessage?.({ data: '{"a":1}' });
    socket.onmessage?.({ data: new ArrayBuffer(2) });
    expect(got).toEqual(['{"a":1}']);
    const closes: CloseInfo[] = [];
    t.onClose((c) => closes.push(c));
    socket.remoteClose(1006, "");
    expect(closes[0]).toMatchObject({ by: "remote", code: 1006 });
    expect(t.state).toBe("closed");
  });

  it("rejects when the socket closes before opening", async () => {
    const connect = webSocketConnector("ws://host/ws", {
      WebSocket: FakeSocket as unknown as new (url: string) => WebSocketLike,
    });
    const pending = connect();
    (FakeSocket.last as FakeSocket).remoteClose(1006, "refused");
    await expect(pending).rejects.toThrow("refused");
  });

  it("closes with a normal closure code", async () => {
    const connect = webSocketConnector("ws://host/ws", {
      WebSocket: FakeSocket as unknown as new (url: string) => WebSocketLike,
    });
    const pending = connect();
    const socket = FakeSocket.last as FakeSocket;
    socket.open();
    const t = await pending;
    t.close("done");
    expect(socket.closedWith).toEqual([1000, "done"]);
    expect(t.state).toBe("closed");
  });
});
