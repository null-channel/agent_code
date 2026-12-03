import { describe, expect, it } from "vitest";
import { normaliseServerUrl, PAGE_SERVER_ID, pageServer, ServerList } from "./servers";

describe("normaliseServerUrl", () => {
  it.each([
    ["devbox:7433", "ws://devbox:7433/ws"],
    ["http://127.0.0.1:7433", "ws://127.0.0.1:7433/ws"],
    ["https://devbox.example:7433/", "wss://devbox.example:7433/ws"],
    ["wss://devbox.example:7433", "wss://devbox.example:7433/ws"],
    ["ws://host/custom/ws", "ws://host/custom/ws"],
    ["  ws://host:1/ws#x ", "ws://host:1/ws"],
  ])("%s -> %s", (input, out) => {
    expect(normaliseServerUrl(input)).toBe(out);
  });

  it.each([
    "",
    "ftp://host",
    "javascript:alert(1)",
    "ws://user:act_secret@host/ws",
    "ws://host/ws?token=act_x",
    "ws://",
  ])("refuses %s", (input) => {
    expect(normaliseServerUrl(input)).toBeNull();
  });
});

describe("pageServer", () => {
  it("is the page's origin over HTTP(S)", () => {
    expect(pageServer({ protocol: "http:", host: "127.0.0.1:7433" })).toEqual({
      url: "ws://127.0.0.1:7433/ws",
      name: "127.0.0.1:7433",
    });
    expect(pageServer({ protocol: "https:", host: "devbox" })?.url).toBe("wss://devbox/ws");
  });

  it("is none for other pages", () => {
    expect(pageServer({ protocol: "file:", host: "" })).toBeNull();
    expect(pageServer({ protocol: "tauri:", host: "localhost" })).toBeNull();
  });
});

describe("ServerList", () => {
  const page = { url: "ws://localhost:7433/ws", name: "localhost:7433" };

  it("offers the page's server first and persists tokens in storage", () => {
    const list = new ServerList(window.localStorage, page);
    expect(list.current()?.id).toBe(PAGE_SERVER_ID);
    const added = list.add({ name: "devbox", url: "wss://devbox/ws", token: "act_1" });
    expect(list.current()?.id).toBe(added.id);
    list.update(PAGE_SERVER_ID, { token: "act_page" });

    const again = new ServerList(window.localStorage, page);
    expect(again.getSnapshot().servers.map((s) => [s.id === PAGE_SERVER_ID, s.token])).toEqual([
      [true, "act_page"],
      [false, "act_1"],
    ]);
    expect(again.current()?.id).toBe(added.id);
  });

  it("keeps the page server's URL, and only forgets its token on remove", () => {
    const list = new ServerList(window.localStorage, page);
    list.update(PAGE_SERVER_ID, { url: "ws://elsewhere/ws", token: "act_x" });
    expect(list.current()?.url).toBe(page.url);
    list.remove(PAGE_SERVER_ID);
    expect(list.current()).toEqual({ id: PAGE_SERVER_ID, ...page });
  });

  it("removes a server and moves the current one", () => {
    const list = new ServerList(null, null);
    const a = list.add({ name: "a", url: "ws://a/ws" });
    const b = list.add({ name: "b", url: "ws://b/ws" });
    expect(list.current()?.id).toBe(b.id);
    list.remove(b.id);
    expect(list.current()?.id).toBe(a.id);
    list.update(a.id, { token: "act_t" });
    expect(list.current()?.token).toBe("act_t");
    list.update(a.id, { token: undefined });
    expect(list.current()?.token).toBeUndefined();
  });

  it("ignores corrupt storage", () => {
    window.localStorage.setItem("agentcode.web.servers.v1", "{not json");
    expect(new ServerList(window.localStorage, null).getSnapshot()).toEqual({
      servers: [],
      currentId: null,
    });
  });
});
