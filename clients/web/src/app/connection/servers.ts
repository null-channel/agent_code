// The servers this browser knows: name, WebSocket URL and token, with one marked current.
// Kept in the browser's local storage and nowhere else. A token never goes into a URL.
//
// When the page itself is served by an agentcode server, that server (the page's own
// origin, `/ws`) is offered first as the "page" entry. It cannot be removed, only given a
// token.

import { type ReadableStore, ValueStore } from "@agentcode/client";

/** One known server. */
export interface SavedServer {
  /** Local id: `page` for the server that served the page, otherwise random. */
  readonly id: string;
  /** Display name. */
  readonly name: string;
  /** The WebSocket URL, for example `wss://devbox.example:7433/ws`. */
  readonly url: string;
  /** The access token (`act_...`). Absent when none is needed or none is known yet. */
  readonly token?: string;
}

/** Everything the list holds. */
export interface ServersState {
  readonly servers: readonly SavedServer[];
  /** The server the app is connected to, or null when none is chosen. */
  readonly currentId: string | null;
}

/** The id of the server that served the page. */
export const PAGE_SERVER_ID = "page";

const STORAGE_KEY = "agentcode.web.servers.v1";

/** What is written to storage. */
interface Stored {
  servers: { id: string; name: string; url: string; token?: string }[];
  currentId: string | null;
}

/**
 * Turns what a person typed into a WebSocket URL: `http` becomes `ws`, `https` becomes
 * `wss`, a bare `host:port` gets `ws://`, and an empty path gets `/ws`. Returns null when
 * it is not a usable URL. Credentials and query strings are refused: a token never goes
 * into a URL.
 */
export function normaliseServerUrl(input: string): string | null {
  let text = input.trim();
  if (text === "") return null;
  if (!/^[a-z][a-z0-9+.-]*:\/\//i.test(text)) text = `ws://${text}`;
  let url: URL;
  try {
    url = new URL(text);
  } catch {
    return null;
  }
  const scheme = url.protocol.toLowerCase();
  if (scheme === "http:") url.protocol = "ws:";
  else if (scheme === "https:") url.protocol = "wss:";
  else if (scheme !== "ws:" && scheme !== "wss:") return null;
  if (url.username !== "" || url.password !== "" || url.search !== "") return null;
  url.hash = "";
  if (url.pathname === "" || url.pathname === "/") url.pathname = "/ws";
  return url.toString();
}

/** The server that served the page, when it was served over HTTP(S). */
export function pageServer(location: {
  readonly protocol: string;
  readonly host: string;
}): { url: string; name: string } | null {
  if (location.protocol !== "http:" && location.protocol !== "https:") return null;
  if (location.host === "") return null;
  const scheme = location.protocol === "https:" ? "wss:" : "ws:";
  return { url: `${scheme}//${location.host}/ws`, name: location.host };
}

/** A random local id for a saved server. */
function newId(): string {
  const bytes = new Uint8Array(6);
  globalThis.crypto.getRandomValues(bytes);
  return `s_${Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("")}`;
}

function readStored(storage: Storage | null): Stored | null {
  if (storage === null) return null;
  try {
    const raw = storage.getItem(STORAGE_KEY);
    if (raw === null) return null;
    const parsed = JSON.parse(raw) as Partial<Stored>;
    if (!Array.isArray(parsed.servers)) return null;
    const servers = parsed.servers.filter(
      (s): s is Stored["servers"][number] =>
        typeof s === "object" &&
        s !== null &&
        typeof s.id === "string" &&
        typeof s.name === "string" &&
        typeof s.url === "string" &&
        (s.token === undefined || typeof s.token === "string"),
    );
    const currentId = typeof parsed.currentId === "string" ? parsed.currentId : null;
    return { servers, currentId };
  } catch {
    return null;
  }
}

function clean(s: SavedServer): SavedServer {
  const out: { id: string; name: string; url: string; token?: string } = {
    id: s.id,
    name: s.name,
    url: s.url,
  };
  if (s.token !== undefined && s.token !== "") out.token = s.token;
  return out;
}

/** The list of servers, persisted to local storage on every change. */
export class ServerList implements ReadableStore<ServersState> {
  private readonly value: ValueStore<ServersState>;

  /**
   * `storage` is `window.localStorage` (null to keep nothing). `page` is the server that
   * served the page (see `pageServer`), offered first.
   */
  constructor(
    private readonly storage: Storage | null,
    page: { url: string; name: string } | null,
    initial: readonly Omit<SavedServer, "id">[] = [],
  ) {
    const stored = readStored(storage);
    let servers: SavedServer[] = (stored?.servers ?? []).map(clean);
    let currentId = stored?.currentId ?? null;
    for (const s of initial) {
      if (!servers.some((x) => x.url === s.url)) servers.push(clean({ ...s, id: newId() }));
    }
    if (page !== null) {
      const held = servers.find((s) => s.id === PAGE_SERVER_ID);
      const entry = clean({
        ...page,
        id: PAGE_SERVER_ID,
        ...(held?.token ? { token: held.token } : {}),
      });
      servers = [entry, ...servers.filter((s) => s.id !== PAGE_SERVER_ID)];
    } else {
      servers = servers.filter((s) => s.id !== PAGE_SERVER_ID);
    }
    if (currentId === null || !servers.some((s) => s.id === currentId)) {
      currentId = servers[0]?.id ?? null;
    }
    this.value = new ValueStore<ServersState>({ servers, currentId });
  }

  readonly getSnapshot = (): ServersState => this.value.getSnapshot();

  readonly subscribe = (listener: () => void): (() => void) => this.value.subscribe(listener);

  /** The current server, if any. */
  current(): SavedServer | null {
    const { servers, currentId } = this.getSnapshot();
    return servers.find((s) => s.id === currentId) ?? null;
  }

  /** Adds a server (or updates the one with the same URL) and returns it. */
  add(server: Omit<SavedServer, "id">, makeCurrent = true): SavedServer {
    const state = this.getSnapshot();
    const same = state.servers.find((s) => s.url === server.url);
    const entry = clean({ ...server, id: same?.id ?? newId() });
    const servers = same
      ? state.servers.map((s) => (s.id === same.id ? entry : s))
      : [...state.servers, entry];
    this.set({ servers, currentId: makeCurrent ? entry.id : state.currentId });
    return entry;
  }

  /** Changes a server's name, URL or token. A token of `undefined` removes it. */
  update(id: string, patch: { name?: string; url?: string; token?: string | undefined }): void {
    const state = this.getSnapshot();
    const servers = state.servers.map((s) => {
      if (s.id !== id) return s;
      const next: { id: string; name: string; url: string; token?: string } = {
        id: s.id,
        name: patch.name ?? s.name,
        // The page server's URL is the page's origin; it is not editable.
        url: s.id === PAGE_SERVER_ID ? s.url : (patch.url ?? s.url),
      };
      const token = "token" in patch ? patch.token : s.token;
      if (token !== undefined) next.token = token;
      return clean(next);
    });
    this.set({ ...state, servers });
  }

  /** Forgets a server and its token. The page server stays; only its token is dropped. */
  remove(id: string): void {
    if (id === PAGE_SERVER_ID) {
      this.update(id, { token: undefined });
      return;
    }
    const state = this.getSnapshot();
    const servers = state.servers.filter((s) => s.id !== id);
    const currentId = state.currentId === id ? (servers[0]?.id ?? null) : state.currentId;
    this.set({ servers, currentId });
  }

  /** Marks a server current. */
  setCurrent(id: string): void {
    const state = this.getSnapshot();
    if (state.currentId === id || !state.servers.some((s) => s.id === id)) return;
    this.set({ ...state, currentId: id });
  }

  private set(next: ServersState): void {
    if (!this.value.set(next)) return;
    if (this.storage === null) return;
    const stored: Stored = { servers: next.servers.map(clean), currentId: next.currentId };
    try {
      this.storage.setItem(STORAGE_KEY, JSON.stringify(stored));
    } catch {
      // Storage full or disabled: the list still works for this page's lifetime.
    }
  }
}
