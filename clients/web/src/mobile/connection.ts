import {
  AgentClient,
  type Connector,
  type ServerStore,
  ValueStore,
  webSocketConnector,
} from "@agentcode/client";
import type { InitializeResult } from "@agentcode/protocol";
import { APP_VERSION } from "../app/version";

import { mobileEndpoint } from "../common/mobile-endpoint";
import type { LoginStore } from "./login";

export interface Active {
  readonly client: AgentClient;
  readonly server: ServerStore;
  readonly info: InitializeResult;
  readonly online: boolean;
}

interface State {
  readonly address: string;
  readonly busy: boolean;
  readonly error: string | null;
  readonly active: Active | null;
  readonly resuming?: boolean;
  readonly forgetting?: boolean;
  readonly storageWarning?: string | undefined;
}

const idle: State = { address: "", busy: false, error: null, active: null };

/** Only the native login store can keep credentials across processes. */
export class MobileConnection {
  private readonly state = new ValueStore<State>(idle);
  readonly subscribe = this.state.subscribe;
  readonly getSnapshot = this.state.getSnapshot;
  private dispose?: () => void;

  constructor(
    private readonly connectorFor: (endpoint: string) => Connector = webSocketConnector,
    private readonly storage?: LoginStore,
  ) {}

  get canRemember() {
    return this.storage !== undefined;
  }

  readonly restore = async () => {
    if (!this.storage || this.dispose || this.getSnapshot().busy) return;
    const pending = { ...idle, busy: true, resuming: true };
    this.state.set(pending);
    try {
      const login = await this.storage.read();
      if (this.getSnapshot() !== pending) return;
      if (login) this.start(login.address, login.token, "token", true, login.serverId);
      else this.state.set(idle);
    } catch {
      if (this.getSnapshot() === pending)
        this.close("Couldn’t read the saved login. Pair again to replace it.");
    }
  };

  readonly close = (error: string | null = null) => {
    this.dispose?.();
    delete this.dispose;
    this.state.set({ ...idle, address: this.getSnapshot().address, error });
  };

  readonly disconnect = (error: string | null = null) => {
    const forget = this.getSnapshot().active || this.getSnapshot().resuming;
    this.close(error);
    if (!forget || !this.storage) return;
    const next = this.getSnapshot();
    const pending = { ...next, forgetting: true };
    this.state.set(pending);
    void this.storage.write(null).then(
      () => {
        if (this.getSnapshot() === pending) this.state.set(next);
      },
      () => {
        if (this.getSnapshot() === pending)
          this.state.set({
            ...next,
            storageWarning:
              "Couldn’t erase the saved login. Revoke this device’s token in Settings → Access.",
          });
      },
    );
  };

  readonly connect = (input: string, secret: string, method: "pair" | "token", remember = false) =>
    this.start(input, secret, method, remember);

  private start(
    input: string,
    secret: string,
    method: "pair" | "token",
    remember: boolean,
    serverId?: string,
  ) {
    if (this.dispose) return;
    const address = mobileEndpoint(input);
    if (!address) {
      this.disconnect("Enter a secure server address such as wss://devbox.example:7433.");
      return;
    }
    const credential = secret.trim();
    if (!credential) {
      this.disconnect("Enter a pairing code or access token.");
      return;
    }
    const open = this.connectorFor(address);
    let opened = false;
    const client = new AgentClient({
      client: { name: "agentcode.mobile", version: APP_VERSION, kind: "other" },
      connect: async () => {
        const transport = await open();
        opened = true;
        return transport;
      },
      ...(method === "pair" ? { pairingCode: credential } : { token: credential }),
      keepaliveMs: 15_000,
    });

    this.state.set({ ...idle, address, busy: true, resuming: !!serverId });
    // Wait for attach to finish before starting the feed or closing a refused login.
    const off = client.status.subscribe(() =>
      queueMicrotask(() => {
        const status = client.status.getSnapshot();
        const active = this.getSnapshot().active;
        if (status.state === "connected") {
          const info = status.handshake.initialize;
          if (!Array.isArray(info.scopes) || !info.scopes.includes("read")) {
            this.disconnect("Reading chats requires the read scope. Pair again with read access.");
            return;
          }
          const expected = active?.info.server.id ?? serverId;
          if (expected && info.server.id !== expected) {
            this.disconnect(
              "The server identity changed. Check the address before connecting again.",
            );
            return;
          }
          if (!active && !serverId && this.storage) {
            const token = client.currentToken;
            void this.storage
              .write(remember && token ? { address, token, serverId: info.server.id } : null)
              .catch(() => {
                if (this.getSnapshot().active?.client === client)
                  this.state.set({
                    ...this.getSnapshot(),
                    storageWarning: remember
                      ? "Couldn’t save your login. You’ll need to sign in again next time."
                      : "Couldn’t erase the previous login. Revoke it in Settings → Access.",
                  });
              });
          }
          this.state.set({
            ...idle,
            address,
            storageWarning: this.getSnapshot().storageWarning,
            active: { client, server: active?.server ?? client.server(), info, online: true },
          });
        } else if (status.state === "disconnected") {
          // Never print remote error strings. They can include credentials.
          if (status.retryInMs === null) {
            this.disconnect(
              "Connection refused. Check the server version and use a fresh code or token.",
            );
          } else if (!active) {
            const { hostname, port } = new URL(address);
            this.close(
              opened
                ? "The secure connection closed during sign-in. Check that the address points to agentcode and try a fresh code or token."
                : `Couldn’t open a secure connection to ${hostname} on port ${port || "443 (default)"}. No ${method === "pair" ? "pairing code" : "token"} was sent. Check the port in Settings → Access, Wi-Fi and certificate trust.`,
            );
            if (serverId)
              this.state.set({
                ...this.getSnapshot(),
                resuming: true,
                error: `Couldn’t reconnect to ${hostname} on port ${port || "443"}. Your login is still saved.`,
              });
          } else {
            // Leave the open chat and draft mounted during transient failures.
            this.state.set({ ...this.getSnapshot(), active: { ...active, online: false } });
          }
        }
      }),
    );
    this.dispose = () => {
      off();
      client.close();
      client.releaseServer();
    };
    client.start();
  }
}
