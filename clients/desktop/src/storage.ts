// The web app's `storage`, kept by the shell instead of the web view's localStorage: the
// server list goes to `servers.json` in the app's data directory with each token in the
// operating system's credential store (or a private file), everything else (theme, desktop
// preferences) to `settings.json`. See src-tauri/src/store.
//
// The web app reads storage synchronously, so everything is loaded before it mounts and
// kept in memory; writes go to the shell in the background, in order.

import { errorText, type Host } from "./host";

/**
 * The key under which the web app's `ServerList` keeps its list (`STORAGE_KEY` in
 * clients/web/src/app/connection/servers.ts). A test fails if the web app stops using it.
 */
export const SERVERS_KEY = "agentcode.web.servers.v1";

/** One server, as the shell's `servers_load` and `servers_save` carry it. */
export interface StoredServer {
  readonly id: string;
  readonly name: string;
  readonly url: string;
  readonly token?: string;
}

export interface StoredServers {
  readonly servers: readonly StoredServer[];
  readonly currentId: string | null;
}

/** The part of the DOM `Storage` the web app uses. */
export type StorageLike = Pick<
  Storage,
  "getItem" | "setItem" | "removeItem" | "clear" | "key" | "length"
>;

function parseServers(text: string): StoredServers | null {
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    return null;
  }
  if (typeof parsed !== "object" || parsed === null) return null;
  const p = parsed as { servers?: unknown; currentId?: unknown };
  if (!Array.isArray(p.servers)) return null;
  const servers: StoredServer[] = [];
  for (const s of p.servers as unknown[]) {
    if (typeof s !== "object" || s === null) continue;
    const { id, name, url, token } = s as Record<string, unknown>;
    if (typeof id !== "string" || typeof name !== "string" || typeof url !== "string") continue;
    servers.push({
      id,
      name,
      url,
      ...(typeof token === "string" && token !== "" ? { token } : {}),
    });
  }
  return { servers, currentId: typeof p.currentId === "string" ? p.currentId : null };
}

export class DesktopStorage implements StorageLike {
  private servers: StoredServers;
  private readonly settings: Map<string, string>;
  private writes: Promise<void> = Promise.resolve();

  private constructor(
    private readonly host: Host,
    servers: StoredServers,
    settings: Record<string, string>,
    private readonly onError: (message: string) => void,
  ) {
    this.servers = servers;
    this.settings = new Map(Object.entries(settings));
  }

  /** Loads the server list (with tokens) and the settings from the shell. */
  static async load(
    host: Host,
    onError: (message: string) => void = (m) => console.warn(`[agentcode desktop] ${m}`),
  ): Promise<DesktopStorage> {
    const [servers, settings] = await Promise.all([
      host.invoke<StoredServers>("servers_load"),
      host.invoke<Record<string, string>>("settings_load"),
    ]);
    return new DesktopStorage(host, servers, settings, onError);
  }

  /** The server list as last written. */
  get serverList(): StoredServers {
    return this.servers;
  }

  get length(): number {
    return this.settings.size + 1;
  }

  key(index: number): string | null {
    if (index === 0) return SERVERS_KEY;
    return [...this.settings.keys()][index - 1] ?? null;
  }

  getItem(key: string): string | null {
    if (key === SERVERS_KEY) return JSON.stringify(this.servers);
    return this.settings.get(key) ?? null;
  }

  setItem(key: string, value: string): void {
    if (key === SERVERS_KEY) {
      const list = parseServers(value);
      if (list === null) return;
      this.servers = list;
      this.write("servers_save", { list });
      return;
    }
    if (this.settings.get(key) === value) return;
    this.settings.set(key, value);
    this.write("settings_set", { key, value });
  }

  removeItem(key: string): void {
    if (key === SERVERS_KEY) {
      this.setItem(SERVERS_KEY, JSON.stringify({ servers: [], currentId: null }));
      return;
    }
    if (!this.settings.delete(key)) return;
    this.write("settings_set", { key, value: null });
  }

  clear(): void {
    for (const key of [...this.settings.keys()]) this.removeItem(key);
    this.removeItem(SERVERS_KEY);
  }

  /** Resolves when every write so far has reached the shell. */
  flush(): Promise<void> {
    return this.writes;
  }

  private write(command: string, args: Record<string, unknown>): void {
    this.writes = this.writes.then(() =>
      this.host.invoke<void>(command, args).catch((error: unknown) => {
        this.onError(`could not save (${command}): ${errorText(error)}`);
      }),
    );
  }
}
