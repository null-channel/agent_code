import { mobileEndpoint } from "../common/mobile-endpoint";

export interface Login {
  readonly address: string;
  readonly serverId: string;
  readonly token: string;
}

export interface LoginStore {
  read(): Promise<Login | null>;
  write(login: Login | null): Promise<void>;
}

// The host processes requests in order. On timeout close the port so a late
// response can never reach the next request. No web storage fallback.
export function portStore(port: MessagePort): LoginStore {
  const replies: ((response: string) => void)[] = [];
  port.onmessage = (event) => replies.shift()?.(event.data);
  function send(request: string): Promise<string> {
    return new Promise((resolve, reject) => {
      const timer = window.setTimeout(() => {
        port.close();
        for (const reply of replies.splice(0)) reply("error");
      }, 5000);
      replies.push((response) => {
        window.clearTimeout(timer);
        if (response === "error") reject(new Error("Device storage unavailable"));
        else resolve(response);
      });
      port.postMessage(request);
    });
  }
  return {
    async read() {
      const response = await send("read");
      if (response === "empty") return null;
      const login: Login = JSON.parse(response);
      if (
        typeof login.address !== "string" ||
        mobileEndpoint(login.address) !== login.address ||
        typeof login.serverId !== "string" ||
        !login.serverId ||
        typeof login.token !== "string" ||
        !login.token.trim()
      )
        throw new Error("Invalid saved login");
      return login;
    },
    async write(login) {
      if ((await send(login ? `save:${JSON.stringify(login)}` : "forget")) !== "ok")
        throw new Error("Could not update saved login");
    },
  };
}

export function devicePorts(): Promise<{ login: LoginStore; alerts?: MessagePort } | undefined> {
  if (location.origin !== "https://localhost" || !navigator.userAgent.includes("Android"))
    return Promise.resolve(undefined);
  return new Promise((resolve) => {
    const finish = (ports?: readonly MessagePort[]) => {
      window.removeEventListener("message", receive);
      window.clearTimeout(timer);
      resolve(
        ports?.[0]
          ? { login: portStore(ports[0]), ...(ports[1] && { alerts: ports[1] }) }
          : undefined,
      );
    };
    const receive = (event: MessageEvent) => {
      if (
        event.isTrusted &&
        event.source === null &&
        event.data === "agentcode.login.v1" &&
        event.ports[0]
      )
        finish(event.ports);
    };
    const timer = window.setTimeout(() => finish(), 3500);
    window.addEventListener("message", receive);
  });
}
