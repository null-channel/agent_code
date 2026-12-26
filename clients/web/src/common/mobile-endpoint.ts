/** Android accepts host[:port] and HTTPS input, but always connects over WSS. */
export function mobileEndpoint(input: string): string | null {
  const text = input.trim();
  if (!text || text.startsWith("act_") || /[?#@\\\s]/.test(text)) return null;
  try {
    const url = new URL(text.includes("://") ? text : `wss://${text}`);
    if (url.protocol === "https:") url.protocol = "wss:";
    if (url.protocol !== "wss:" || url.username || url.password) return null;
    if (url.pathname === "/") url.pathname = "/ws";
    return url.href;
  } catch {
    return null;
  }
}

/** A local address belongs to this computer, not the phone. A wildcard is a bind address. */
export function phoneAddress(address: string): string | null {
  if (!/^wss:\/\//i.test(address)) return null;
  const endpoint = mobileEndpoint(address);
  if (!endpoint) return null;
  // URL normalises numeric IPv4 and compressed IPv6 before these checks.
  const host = new URL(endpoint).hostname.replace(/\.$/, "");
  if (
    !host ||
    host === "localhost" ||
    host.endsWith(".localhost") ||
    host === "0.0.0.0" ||
    host.startsWith("127.") ||
    host === "[::]" ||
    host === "[::1]" ||
    /^\[::ffff:(?:0:0|7f[0-9a-f]{2}:[0-9a-f]+)\]$/.test(host)
  )
    return null;
  return endpoint;
}
