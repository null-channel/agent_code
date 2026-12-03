//! `token create | list | revoke` and `pair`.
//!
//! A token's secret and a pairing code are printed once, by the command
//! that exists to show them, and never logged.

use std::path::PathBuf;

use ac_protocol::methods::{
    AuthPairStart, AuthPairStartParams, AuthTokenCreate, AuthTokenCreateParams, AuthTokenList,
    AuthTokenListParams, AuthTokenRevoke, AuthTokenRevokeParams,
};
use ac_protocol::model::Scope;
use ac_protocol::{Timestamp, TokenId};
use serde_json::json;
use time::OffsetDateTime;

use super::Ctx;
use super::when::duration;
use crate::cli::{PairArgs, TokenCommand};
use crate::error::{CliError, CliResult};
use crate::output::{Table, print_json, println_out};
use crate::paths::write_private_file;

fn scopes(names: &[String], default: &[Scope]) -> CliResult<Vec<Scope>> {
    if names.is_empty() {
        return Ok(default.to_vec());
    }
    names
        .iter()
        .flat_map(|n| n.split(','))
        .map(|n| match Scope::parse(n.trim()) {
            Scope::Unknown(s) => Err(CliError::new(format!(
                "`{s}` is not a scope (read, operate or admin)"
            ))),
            s => Ok(s),
        })
        .collect()
}

fn scope_list(s: &[Scope]) -> String {
    s.iter().map(Scope::as_str).collect::<Vec<_>>().join(",")
}

/// `agentcode token ...`.
pub async fn token(ctx: &Ctx, cmd: TokenCommand) -> CliResult {
    let client = ctx.client().await?;
    match cmd {
        TokenCommand::Create {
            name,
            scopes: names,
            expires_in,
            save,
        } => {
            let scopes = scopes(&names, &[Scope::Read, Scope::Operate])?;
            let expires_at = expires_in
                .as_deref()
                .map(|d| -> CliResult<Timestamp> {
                    let d = time::Duration::try_from(duration(d)?)
                        .map_err(|e| CliError::new(e.to_string()))?;
                    Ok(Timestamp::from_datetime(OffsetDateTime::now_utc() + d))
                })
                .transpose()?;
            let r = client
                .call::<AuthTokenCreate>(AuthTokenCreateParams {
                    name,
                    scopes,
                    expires_at,
                    idempotency_key: None,
                })
                .await?;
            created(ctx, &r.token, &r.secret, save)
        }
        TokenCommand::List => {
            let tokens = client
                .call::<AuthTokenList>(AuthTokenListParams {})
                .await?
                .tokens;
            if ctx.json() {
                return print_json(&tokens);
            }
            let mut t = Table::new(["ID", "NAME", "SCOPES", "CREATED", "LAST USED", "EXPIRES"]);
            for k in &tokens {
                t.row([
                    k.id.to_string(),
                    k.name.clone(),
                    scope_list(&k.scopes),
                    k.created_at.to_string(),
                    k.last_used_at
                        .map_or_else(|| "-".to_owned(), |t| t.to_string()),
                    k.expires_at
                        .map_or_else(|| "never".to_owned(), |t| t.to_string()),
                ]);
            }
            t.print_or("No tokens.")
        }
        TokenCommand::Revoke { id } => {
            let token_id =
                TokenId::parse(&id).map_err(|e| CliError::new(format!("`{id}`: {e}")))?;
            client
                .call::<AuthTokenRevoke>(AuthTokenRevokeParams {
                    token_id,
                    idempotency_key: None,
                })
                .await?;
            if ctx.json() {
                return print_json(&json!({"revoked": id}));
            }
            println_out(&format!("Revoked token {id}."))
        }
    }
}

fn created(
    ctx: &Ctx,
    token: &ac_protocol::model::TokenInfo,
    secret: &str,
    save: Option<PathBuf>,
) -> CliResult {
    if let Some(path) = &save {
        write_private_file(path, format!("{secret}\n").as_bytes())
            .map_err(|e| CliError::new(format!("{}: {e}", path.display())))?;
    }
    if ctx.json() {
        let mut v = json!({"token": token});
        match &save {
            Some(p) => v["saved_to"] = json!(p),
            None => v["secret"] = json!(secret),
        }
        return print_json(&v);
    }
    println_out(&format!(
        "Created token {} ({}) with scopes {}.",
        token.id,
        token.name,
        scope_list(&token.scopes)
    ))?;
    match save {
        Some(p) => println_out(&format!("The secret was written to {}.", p.display())),
        None => {
            println_out("Its secret is shown only now; store it somewhere safe:")?;
            println_out(secret)
        }
    }
}

/// `agentcode pair`.
pub async fn pair(ctx: &Ctx, args: PairArgs) -> CliResult {
    let client = ctx.client().await?;
    let scopes = if args.scopes.is_empty() {
        None
    } else {
        Some(scopes(&args.scopes, &[])?)
    };
    let r = client
        .call::<AuthPairStart>(AuthPairStartParams {
            scopes,
            name: args.name,
            ttl_secs: args.ttl,
            idempotency_key: None,
        })
        .await?;
    if ctx.json() {
        return print_json(&r);
    }
    println_out(&format!(
        "Pairing code: {}\nIt works once and expires at {}.",
        r.code, r.expires_at
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_scopes() {
        assert_eq!(
            scopes(&["read,admin".into()], &[]).unwrap(),
            vec![Scope::Read, Scope::Admin]
        );
        assert_eq!(scopes(&[], &[Scope::Read]).unwrap(), vec![Scope::Read]);
        assert!(scopes(&["root".into()], &[]).is_err());
    }
}
