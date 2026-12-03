//! Which addresses `web_fetch` treats as private: loopback, link-local,
//! private ranges, carrier-grade NAT, unspecified, multicast and broadcast
//! addresses, IPv6 unique-local and site-local addresses, IPv4 addresses
//! embedded in IPv6 (mapped, compatible, NAT64, 6to4), and well-known cloud
//! metadata names. A fetch to such a host needs a rule naming it; and a
//! resolver that refuses such addresses at connect time stops a public
//! name from resolving to one later (DNS rebinding).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use url::{Host, Url};

/// Host names that always mean the local machine or a metadata service.
const PRIVATE_NAMES: &[&str] = &[
    "localhost",
    "metadata",
    "metadata.google.internal",
    "metadata.goog",
    "instance-data",
    "instance-data.ec2.internal",
];

/// True for an address `web_fetch` treats as private.
pub(crate) fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_private_v4(v4),
        IpAddr::V6(v6) => is_private_v6(v6),
    }
}

fn is_private_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || a == 0
        || (a == 100 && (64..128).contains(&b)) // carrier-grade NAT, Alibaba metadata
        || (a == 192 && b == 0 && c == 0) // IETF protocol assignments
        || (a == 198 && (b == 18 || b == 19)) // benchmarking
        || a >= 240 // reserved
}

fn is_private_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_private_v4(v4);
    }
    let seg = ip.segments();
    // IPv4-compatible (::a.b.c.d), NAT64 (64:ff9b::/96) and 6to4 (2002::/16)
    // carry an IPv4 address that may be reached.
    let embedded = |hi: u16, lo: u16| Ipv4Addr::from((u32::from(hi) << 16) | u32::from(lo));
    if seg[..6] == [0, 0, 0, 0, 0, 0] && !ip.is_unspecified() && !ip.is_loopback() {
        return is_private_v4(embedded(seg[6], seg[7]));
    }
    if seg[0] == 0x64 && seg[1] == 0xff9b && seg[2..6] == [0, 0, 0, 0] {
        return is_private_v4(embedded(seg[6], seg[7]));
    }
    if seg[0] == 0x2002 {
        return is_private_v4(embedded(seg[1], seg[2]));
    }
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (seg[0] & 0xfe00) == 0xfc00 // unique local, fd00:ec2::254 among them
        || (seg[0] & 0xffc0) == 0xfe80 // link-local
        || (seg[0] & 0xffc0) == 0xfec0 // site-local
}

/// True for a host name that always means a private place.
pub(crate) fn is_private_name(name: &str) -> bool {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    PRIVATE_NAMES.contains(&name.as_str()) || name.ends_with(".localhost")
}

/// Whether a URL's host is private by its text alone: an address literal in
/// a private range or a private name. Nothing is resolved here: a lookup
/// before permission would already send the name (and anything encoded in
/// it) to a DNS server. Names are checked by [`GuardedResolver`] when the
/// request connects.
pub(crate) fn url_is_private(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => is_private_v4(ip),
        Some(Host::Ipv6(ip)) => is_private_v6(ip),
        Some(Host::Domain(d)) => is_private_name(d),
        None => true,
    }
}

/// The resolver's refusal of a private answer.
#[derive(Debug)]
pub(crate) struct PrivateAnswer(String);

impl std::fmt::Display for PrivateAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} resolves to a loopback, link-local, private-network or metadata address",
            self.0
        )
    }
}

impl std::error::Error for PrivateAnswer {}

/// True when a request failed because [`GuardedResolver`] refused a
/// private answer.
pub(crate) fn is_private_refusal(e: &reqwest::Error) -> bool {
    let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(e);
    while let Some(err) = cur {
        if err.downcast_ref::<PrivateAnswer>().is_some() {
            return true;
        }
        cur = err.source();
    }
    false
}

/// A resolver that refuses names resolving to private addresses, except
/// the proxy hosts the user configured.
#[derive(Debug, Clone, Default)]
pub(crate) struct GuardedResolver {
    /// Host names (lower case) exempt from the check: configured proxies.
    pub exempt: Arc<Vec<String>>,
}

impl Resolve for GuardedResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().trim_end_matches('.').to_ascii_lowercase();
        let exempt = self.exempt.contains(&host);
        Box::pin(async move {
            if !exempt && is_private_name(&host) {
                return Err(refused(&host));
            }
            let addrs: Vec<SocketAddr> =
                tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            if !exempt && addrs.iter().any(|a| is_private_ip(a.ip())) {
                return Err(refused(&host));
            }
            let addrs: Addrs = Box::new(addrs.into_iter());
            Ok(addrs)
        })
    }
}

fn refused(host: &str) -> Box<dyn std::error::Error + Send + Sync> {
    Box::new(PrivateAnswer(host.to_owned()))
}

/// The proxy hosts named in the environment (`HTTP_PROXY` and friends),
/// which the resolver must still reach.
pub(crate) fn proxy_hosts() -> Vec<String> {
    let mut out = Vec::new();
    for var in [
        "HTTP_PROXY",
        "http_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
    ] {
        let Some(v) = std::env::var_os(var) else {
            continue;
        };
        let v = v.to_string_lossy().into_owned();
        let parsed = Url::parse(&v).or_else(|_| Url::parse(&format!("http://{v}")));
        if let Ok(u) = parsed
            && let Some(h) = u.host_str()
        {
            out.push(h.trim_end_matches('.').to_ascii_lowercase());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn private(s: &str) -> bool {
        is_private_ip(s.parse().unwrap())
    }

    #[test]
    fn private_ranges() {
        for a in [
            "127.0.0.1",
            "127.1.2.3",
            "10.0.0.1",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.100.100.200",
            "0.0.0.0",
            "::1",
            "::",
            "fe80::1",
            "fd00:ec2::254",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "::127.0.0.1",
            "64:ff9b::a9fe:a9fe",
            "2002:7f00:1::",
        ] {
            assert!(private(a), "{a}");
        }
        for a in ["93.184.216.34", "1.1.1.1", "2606:4700::1111", "172.32.0.1"] {
            assert!(!private(a), "{a}");
        }
    }

    #[test]
    fn private_names() {
        for n in [
            "localhost",
            "LOCALHOST.",
            "a.localhost",
            "metadata.google.internal",
        ] {
            assert!(is_private_name(n), "{n}");
        }
        assert!(!is_private_name("example.com"));
    }

    #[test]
    fn url_hosts() {
        for u in [
            "http://127.0.0.1:8080/",
            "http://0x7f000001/",
            "http://2130706433/",
            "http://[::1]/",
            "http://169.254.169.254/latest/meta-data/",
            "http://localhost/",
            "http://x.localhost./",
        ] {
            assert!(url_is_private(&Url::parse(u).unwrap()), "{u}");
        }
        // Names are not looked up before permission: that would leak them.
        for u in ["http://93.184.216.34/", "https://secret.attacker.example/"] {
            assert!(!url_is_private(&Url::parse(u).unwrap()), "{u}");
        }
    }

    #[tokio::test]
    async fn a_refused_answer_is_told_apart_from_other_failures() {
        let client = reqwest::Client::builder()
            .no_proxy()
            .dns_resolver(Arc::new(GuardedResolver::default()))
            .build()
            .unwrap();
        let e = client.get("http://localhost:9/").send().await.unwrap_err();
        assert!(is_private_refusal(&e), "{e:?}");
        // An address literal is not resolved; a refused connection is
        // something else.
        let e = client.get("http://127.0.0.1:9/").send().await.unwrap_err();
        assert!(!is_private_refusal(&e), "{e:?}");
    }

    #[tokio::test]
    async fn the_resolver_refuses_private_answers() {
        // Names on the list, and a name whose answer is private (as a
        // rebinding name's would be; an address resolves to itself without
        // the network).
        let r = GuardedResolver::default();
        assert!(r.resolve("localhost".parse().unwrap()).await.is_err());
        assert!(r.resolve("127.0.0.1".parse().unwrap()).await.is_err());
        assert!(r.resolve("169.254.169.254".parse().unwrap()).await.is_err());
        assert!(r.resolve("93.184.216.34".parse().unwrap()).await.is_ok());
        let exempt = GuardedResolver {
            exempt: Arc::new(vec!["localhost".to_owned()]),
        };
        assert!(exempt.resolve("localhost".parse().unwrap()).await.is_ok());
    }
}
