//! `initialize`, tokens and pairing (protocol.md sections 3 and 7).

use ac_protocol::methods::{
    AuthPairRedeemParams, AuthPairStartParams, AuthPairStartResult, AuthTokenCreateParams,
    AuthTokenCreateResult, AuthTokenListResult, AuthTokenRevokeParams, AuthTokenRevokeResult,
    InitializeParams, InitializeResult, ServerCapabilities,
};
use ac_protocol::model::{Scope, TokenInfo};
use ac_protocol::{ErrorObject, PROTOCOL_VERSION, Timestamp, TokenId};
use ac_store::{NewToken, PairingGrant, Redeem, SecretHash, TokenCheck};

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

use super::{Ctx, Reply, ok};
use crate::config::Limits;
use crate::secrets;

/// Failed pairing redemptions across every connection: at most `max` in
/// any `window`; past that, redemptions are refused without looking at the
/// code until the window has moved on.
pub(crate) struct PairingLimiter {
    max: usize,
    window: Duration,
    failures: Mutex<VecDeque<Instant>>,
}

impl PairingLimiter {
    pub(crate) fn new(limits: &Limits) -> Self {
        Self {
            max: usize::try_from(limits.pairing_attempts_global.max(1)).unwrap_or(usize::MAX),
            window: limits.pairing_window,
            failures: Mutex::new(VecDeque::new()),
        }
    }

    fn prune(&self, q: &mut VecDeque<Instant>) {
        let now = Instant::now();
        while q
            .front()
            .is_some_and(|t| now.duration_since(*t) >= self.window)
        {
            q.pop_front();
        }
    }

    /// Takes one attempt from the window, or returns `None` when none is
    /// left. The check and the count are one step, so connections that
    /// redeem at the same moment cannot all slip past the limit while their
    /// codes are being looked up. Give a successful attempt back with
    /// [`PairingLimiter::succeeded`]; a failed one stays counted.
    pub(crate) fn begin(&self) -> Option<Instant> {
        let mut q = self.failures.lock().unwrap_or_else(PoisonError::into_inner);
        self.prune(&mut q);
        if q.len() >= self.max {
            return None;
        }
        let at = Instant::now();
        q.push_back(at);
        Some(at)
    }

    /// Gives back an attempt taken by [`PairingLimiter::begin`] that
    /// succeeded: only failures count against the limit.
    pub(crate) fn succeeded(&self, at: Instant) {
        let mut q = self.failures.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(i) = q.iter().position(|t| *t == at) {
            q.remove(i);
        }
    }
}

fn all_scopes() -> Vec<Scope> {
    vec![Scope::Read, Scope::Operate, Scope::Admin]
}

fn fail(ctx: &mut Ctx<'_>, message: &str) -> Result<Reply, ErrorObject> {
    ctx.conn.close = true;
    Err(ErrorObject::unauthenticated(message))
}

pub(super) async fn initialize(
    ctx: &mut Ctx<'_>,
    p: InitializeParams,
) -> Result<Reply, ErrorObject> {
    if ctx.conn.initialized {
        return Err(ErrorObject::invalid_state(
            "the connection is already initialized",
        ));
    }
    if p.protocol == 0 {
        return Err(ErrorObject::invalid_param(
            "protocol",
            "protocol versions start at 1",
        ));
    }
    let scopes = if ctx.conn.peer.trusted_local {
        all_scopes()
    } else {
        let Some(token) = p.token.as_deref() else {
            return fail(ctx, "a token is required");
        };
        let now = ctx.shared.now();
        let hash = SecretHash::of(token);
        let check = ctx
            .shared
            .db
            .rpc(move |s| async move { s.authenticate(hash, now).await })
            .await?;
        match check {
            TokenCheck::Valid(info) => {
                ctx.conn.token = Some(info.id.clone());
                ctx.conn.token_expires = info.expires_at;
                ctx.shared
                    .conns
                    .set_token(ctx.conn.id, info.id, info.expires_at);
                // An unknown scope grants nothing.
                info.scopes.into_iter().filter(Scope::is_known).collect()
            }
            TokenCheck::Expired(_) => return fail(ctx, "the token has expired"),
            TokenCheck::Unknown => return fail(ctx, "unknown token"),
        }
    };
    ctx.conn.initialized = true;
    ctx.conn.scopes.clone_from(&scopes);
    let observer = &ctx.shared.services.observer;
    observer.client_connected(&p.client.kind);
    if is_remote(&ctx.conn.peer) {
        observer.remote_client();
    }
    ctx.conn.client = Some(p.client);
    ok(InitializeResult {
        protocol: p.protocol.min(PROTOCOL_VERSION),
        server: ctx.shared.config.identity.clone(),
        scopes,
        capabilities: ServerCapabilities {
            workspace: ctx.shared.services.workspace.capabilities(),
        },
    })
}

/// A network peer whose address is not a loopback address.
fn is_remote(peer: &crate::conn::PeerInfo) -> bool {
    if peer.trusted_local {
        return false;
    }
    let Some(addr) = &peer.remote_addr else {
        return false;
    };
    let ip = addr
        .parse::<std::net::SocketAddr>()
        .map(|a| a.ip())
        .or_else(|_| addr.parse::<std::net::IpAddr>());
    ip.is_ok_and(|ip| !ip.is_loopback())
}

pub(super) async fn token_create(
    ctx: &mut Ctx<'_>,
    p: AuthTokenCreateParams,
) -> Result<Reply, ErrorObject> {
    if p.name.trim().is_empty() {
        return Err(ErrorObject::invalid_param("name", "a token needs a name"));
    }
    let now = ctx.shared.now();
    if p.expires_at.is_some_and(|e| e <= now) {
        return Err(ErrorObject::invalid_param(
            "expires_at",
            "the expiry is in the past",
        ));
    }
    let secret = secrets::token_secret()?;
    let token = TokenInfo {
        id: TokenId::generate(),
        name: p.name,
        scopes: p.scopes,
        created_at: now,
        last_used_at: None,
        expires_at: p.expires_at,
    };
    let (t, hash) = (token.clone(), SecretHash::of(&secret));
    ctx.shared
        .db
        .rpc(move |s| async move { s.insert_token(t, hash).await })
        .await?;
    ok(AuthTokenCreateResult { token, secret })
}

pub(super) async fn token_list(ctx: &mut Ctx<'_>) -> Result<Reply, ErrorObject> {
    let tokens = ctx
        .shared
        .db
        .rpc(|s| async move { s.tokens().await })
        .await?;
    ok(AuthTokenListResult { tokens })
}

pub(super) async fn token_revoke(
    ctx: &mut Ctx<'_>,
    p: AuthTokenRevokeParams,
) -> Result<Reply, ErrorObject> {
    let id = p.token_id.clone();
    let existed = ctx
        .shared
        .db
        .rpc(move |s| async move { s.revoke_token(id).await })
        .await?;
    if !existed {
        return Err(ErrorObject::not_found(p.token_id.as_str()));
    }
    ctx.shared.conns.close_token(&p.token_id, ctx.conn.id);
    // A connection that revoked its own token gets the answer, then closes.
    if ctx.conn.token.as_ref() == Some(&p.token_id) {
        ctx.conn.close = true;
    }
    ok(AuthTokenRevokeResult {})
}

pub(super) async fn pair_start(
    ctx: &mut Ctx<'_>,
    p: AuthPairStartParams,
) -> Result<Reply, ErrorObject> {
    let limits = &ctx.shared.config.limits;
    let ttl = match p.ttl_secs {
        None => limits.pairing_ttl,
        Some(0) => return Err(ErrorObject::invalid_param("ttl_secs", "must be positive")),
        Some(s) => std::time::Duration::from_secs(u64::from(s)).min(limits.pairing_ttl_max),
    };
    let now = ctx.shared.now();
    let ttl_ms = i64::try_from(ttl.as_millis()).unwrap_or(i64::MAX);
    let expires_at = Timestamp::from_unix_millis(now.unix_millis().saturating_add(ttl_ms))
        .ok_or_else(|| ErrorObject::internal("pairing expiry out of range"))?;
    let code = secrets::pairing_code()?;
    let grant = PairingGrant {
        scopes: p
            .scopes
            .unwrap_or_else(|| vec![Scope::Read, Scope::Operate]),
        name: p.name,
        expires_at,
    };
    let hash = SecretHash::of(&secrets::normalize_code(&code));
    ctx.shared
        .db
        .rpc(move |s| async move { s.insert_pairing_code(hash, grant, now).await })
        .await?;
    ok(AuthPairStartResult { code, expires_at })
}

pub(super) async fn pair_redeem(
    ctx: &mut Ctx<'_>,
    p: AuthPairRedeemParams,
) -> Result<Reply, ErrorObject> {
    let Some(attempt) = ctx.shared.pairing.begin() else {
        ctx.conn.pair_failures += 1;
        if ctx.conn.pair_failures >= ctx.shared.config.limits.pairing_attempts {
            ctx.conn.close = true;
        }
        return Err(ErrorObject::unauthenticated(
            "too many failed pairing attempts; try again later",
        ));
    };
    let now = ctx.shared.now();
    let secret = match secrets::token_secret() {
        Ok(s) => s,
        Err(e) => {
            ctx.shared.pairing.succeeded(attempt);
            return Err(e);
        }
    };
    let new = NewToken {
        id: TokenId::generate(),
        secret_hash: SecretHash::of(&secret),
        fallback_name: p
            .client_name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "paired client".to_owned()),
    };
    let hash = SecretHash::of(&secrets::normalize_code(&p.code));
    let outcome = ctx
        .shared
        .db
        .rpc(move |s| async move { s.redeem_pairing_code(hash, now, new).await })
        .await;
    match outcome {
        Ok(Redeem::Redeemed(token)) => {
            ctx.shared.pairing.succeeded(attempt);
            ok(AuthTokenCreateResult { token, secret })
        }
        Err(e) => {
            // The store failed; the code was not judged.
            ctx.shared.pairing.succeeded(attempt);
            Err(e)
        }
        Ok(Redeem::Unknown | Redeem::Expired) => {
            ctx.conn.pair_failures += 1;
            if ctx.conn.pair_failures >= ctx.shared.config.limits.pairing_attempts {
                ctx.conn.close = true;
            }
            Err(ErrorObject::unauthenticated(
                "unknown or expired pairing code",
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attempts_are_counted_when_they_begin() {
        let limits = Limits {
            pairing_attempts_global: 3,
            ..Limits::default()
        };
        let l = PairingLimiter::new(&limits);
        // Three attempts in flight at once use up the window before any of
        // them has been judged.
        let a = l.begin().expect("first");
        let _b = l.begin().expect("second");
        let _c = l.begin().expect("third");
        assert!(
            l.begin().is_none(),
            "a fourth concurrent attempt is refused"
        );
        // A success gives its attempt back; failures stay counted.
        l.succeeded(a);
        assert!(l.begin().is_some());
        assert!(l.begin().is_none());
    }
}
