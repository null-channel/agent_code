//! `auth/*`: tokens and pairing.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::TokenId;
use crate::model::{Scope, TokenInfo};
use crate::timestamp::Timestamp;

/// Params of `auth/token/create`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AuthTokenCreateParams {
    /// A name to recognise it by, for example `laptop`.
    pub name: String,
    /// What it may do.
    pub scopes: Vec<Scope>,
    /// When it stops working. Absent for no expiry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<Timestamp>,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `auth/token/create` and `auth/pair/redeem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AuthTokenCreateResult {
    /// The new token's metadata.
    pub token: TokenInfo,
    /// The secret (starts with `act_`). Shown this once; the server keeps
    /// only a hash.
    pub secret: String,
}

/// Params of `auth/token/list`: none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AuthTokenListParams {}

/// Result of `auth/token/list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AuthTokenListResult {
    /// Every token that has not been revoked, oldest first.
    pub tokens: Vec<TokenInfo>,
}

/// Params of `auth/token/revoke`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AuthTokenRevokeParams {
    /// The token to revoke. Connections using it are closed.
    pub token_id: TokenId,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `auth/token/revoke`: empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AuthTokenRevokeResult {}

/// Params of `auth/pair/start`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AuthPairStartParams {
    /// Scopes the redeemed token gets. Absent for `read` and `operate`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scopes: Option<Vec<Scope>>,
    /// Name for the redeemed token. Absent to use the redeeming client's
    /// name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// How long the code stays valid, in seconds. Absent for the server's
    /// default (a few minutes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_secs: Option<u32>,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Result of `auth/pair/start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AuthPairStartResult {
    /// The one-time code to type into the new client.
    pub code: String,
    /// When the code stops working.
    pub expires_at: Timestamp,
}

/// Params of `auth/pair/redeem`. May be sent before `initialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AuthPairRedeemParams {
    /// The code from `auth/pair/start`.
    pub code: String,
    /// The redeeming client's name, used as the token name when the pairing
    /// did not set one. Absent to let the server choose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_name: Option<String>,
    /// Makes a repeat return the first result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}
