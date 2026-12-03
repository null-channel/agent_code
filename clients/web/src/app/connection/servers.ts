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

/**
 * Addresses of an embedding application's own (the desktop shell's `local://` and `ssh://`),
 * besides the WebSocket addresses the page reaches itself.
 */
export interface HostAddresses {
  /**
   * Turns what a person typed into one of the host's own server addresses, or returns null
   * when it is not one (it is then read as a WebSocket address).
   */
  readonly parse?: (input: string) => string | null;
  /** True for an address that needs no token: the host reaches that server itself. */
  readonly needsNoToken?: (url: string) => boolean;
  /** What the address field accepts besides WebSocket addresses, for its hint. */
  readonly hint?: string;
}

/**
 * The list of servers, persisted to storage on every change. Each change is made to what
 * storage holds at that moment, and changes another tab writes are picked up, so two tabs
 * never undo each other's servers. Which server is current is each tab's own; the last one
 * chosen is where a new tab starts.
 */
export class ServerList implements ReadableStore<ServersState> {
  private readonly value: ValueStore<ServersState>;
  private readonly listening: boolean;

  /**
   * `storage` is `window.localStorage` (null to keep nothing). `page` is the server that
   * served the page (see `pageServer`), offered first. `initial` servers are added unless
   * known. `addresses` are the embedding application's own address forms.
   */
  constructor(
    private readonly storage: Storage | null,
    private readonly page: { url: string; name: string } | null,
    initial: readonly Omit<SavedServer, "id">[] = [],
    private readonly addresses: HostAddresses = {},
  ) {
    const stored = this.read();
    const servers = [...stored.servers];
    let added = false;
    for (const s of initial) {
      if (servers.some((x) => x.url === s.url)) continue;
      servers.push(clean({ ...s, id: newId() }));
      added = true;
    }
    const state = this.settle(servers, stored.currentId);
    this.value = new ValueStore<ServersState>(state);
    // Initial servers are kept at once: each later change starts from what storage holds.
    if (added) this.write(state);
    this.listening = storage !== null && typeof window !== "undefined";
    if (this.listening) window.addEventListener("storage", this.onStorage);
  }

  readonly getSnapshot = (): ServersState => this.value.getSnapshot();

  readonly subscribe = (listener: () => void): (() => void) => this.value.subscribe(listener);

  /** Stops listening for other tabs' changes. */
  dispose(): void {
    if (this.listening) window.removeEventListener("storage", this.onStorage);
  }

  /**
   * What a person typed as a server address, as the address to keep: one of the host's
   * own forms, else a WebSocket URL (see `normaliseServerUrl`). Null when it is neither.
   */
  normalise(input: string): string | null {
    const own = this.addresses.parse?.(input) ?? null;
    return own ?? normaliseServerUrl(input);
  }

  /** False for an address the host reaches itself, which needs no token. */
  needsToken(url: string): boolean {
    return !(this.addresses.needsNoToken?.(url) ?? false);
  }

  /** What the address field accepts besides WebSocket addresses, if the host says. */
  get addressHint(): string | undefined {
    return this.addresses.hint;
  }

  /** The current server, if any. */
  current(): SavedServer | null {
    const { servers, currentId } = this.getSnapshot();
    return servers.find((s) => s.id === currentId) ?? null;
  }

  /** Adds a server (or updates the one with the same URL) and returns it. */
  add(server: Omit<SavedServer, "id">, makeCurrent = true): SavedServer {
    const state = this.fresh();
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
    const state = this.fresh();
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
    const state = this.fresh();
    const servers = state.servers.filter((s) => s.id !== id);
    const currentId = state.currentId === id ? (servers[0]?.id ?? null) : state.currentId;
    this.set({ servers, currentId });
  }

  /** Marks a server current. */
  setCurrent(id: string): void {
    const state = this.fresh();
    if (state.currentId === id || !state.servers.some((s) => s.id === id)) return;
    this.set({ ...state, currentId: id });
  }

  /** What storage holds now (nothing when it holds nothing usable). */
  private read(): { servers: SavedServer[]; currentId: string | null } {
    const stored = readStored(this.storage);
    return { servers: (stored?.servers ?? []).map(clean), currentId: stored?.currentId ?? null };
  }

  /** The page server first (keeping a token stored for it), and a current id that exists. */
  private settle(list: readonly SavedServer[], currentId: string | null): ServersState {
    let servers = [...list];
    if (this.page !== null) {
      const held = servers.find((s) => s.id === PAGE_SERVER_ID);
      const entry = clean({
        ...this.page,
        id: PAGE_SERVER_ID,
        ...(held?.token ? { token: held.token } : {}),
      });
      servers = [entry, ...servers.filter((s) => s.id !== PAGE_SERVER_ID)];
    } else {
      servers = servers.filter((s) => s.id !== PAGE_SERVER_ID);
    }
    const current =
      currentId !== null && servers.some((s) => s.id === currentId)
        ? currentId
        : (servers[0]?.id ?? null);
    return { servers, currentId: current };
  }

  /**
   * The list as storage holds it now (another tab may have changed it), with this tab's
   * current server. Without storage, the list held here.
   */
  private fresh(): ServersState {
    const held = this.getSnapshot();
    if (this.storage === null || readStored(this.storage) === null) return held;
    return this.settle(this.read().servers, held.currentId);
  }

  /** Another tab changed the list: take it, keeping this tab's current server. */
  private readonly onStorage = (e: StorageEvent): void => {
    if (e.key !== null && e.key !== STORAGE_KEY) return;
    if (e.storageArea !== null && e.storageArea !== this.storage) return;
    this.value.set(this.fresh());
  };

  private set(next: ServersState): void {
    if (!this.value.set(next)) return;
    this.write(next);
  }

  private write(next: ServersState): void {
    if (this.storage === null) return;
    const stored: Stored = { servers: next.servers.map(clean), currentId: next.currentId };
    try {
      this.storage.setItem(STORAGE_KEY, JSON.stringify(stored));
    } catch {
      // Storage full or disabled: the list still works for this page's lifetime.
    }
  }
}
