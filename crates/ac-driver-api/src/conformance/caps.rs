//! Suite cases for the optional capabilities: fork, rewind, resume,
//! config and images.

use ac_protocol::driver::{DriverErrorCode, ResumeToken};
use ac_protocol::model::{
    ConfigOptionKind, ConfigValue, ContentBlock, ImageBlock, PermissionMode, Rewind,
};

use super::run::{Outcome, Run, SuiteConfig, expect_error, expect_unsupported};
use super::suite::{UNKNOWN, outcome, session, skip};
use crate::driver::Driver;

macro_rules! open_or_return {
    ($driver:expr, $cfg:expr) => {
        match session($driver, $cfg).await {
            Ok(r) => r,
            Err(o) => return o,
        }
    };
}

pub(super) async fn fork(driver: &dyn Driver, cfg: &SuiteConfig) -> Outcome {
    let mut run = open_or_return!(driver, cfg);
    if !run.caps.fork {
        let r = match run.session() {
            Ok(s) => s.fork(None).await,
            Err(e) => Err(e),
        };
        expect_unsupported(&mut run.failures, "fork", r, "fork");
        return outcome(run.finish().await);
    }
    let mut tokens: Vec<ResumeToken> = Vec::new();
    if let Some(turn) = run.plain_turn(cfg.plain.clone()).await
        && let Ok(s) = run.session()
    {
        let at = s.fork(Some(&turn)).await;
        let latest = s.fork(None).await;
        let unknown = s.fork(Some(UNKNOWN)).await;
        for (what, r) in [("fork at a turn", at), ("fork at the latest turn", latest)] {
            match r {
                Ok(t) => tokens.push(t),
                Err(e) => run.fail(format!("{what} failed: {e}")),
            }
        }
        expect_error(
            &mut run.failures,
            "fork at an unknown turn",
            unknown,
            DriverErrorCode::NotFound,
        );
    }
    let mut failures = run.finish().await;
    for token in tokens {
        let mut params = cfg.open.clone();
        params.resume = Some(token);
        match Run::open(driver, cfg, params).await {
            Ok(mut fork) => {
                fork.plain_turn(cfg.plain.clone()).await;
                failures.extend(fork.finish().await);
            }
            Err(e) => failures.push(format!("opening a fork: {e}")),
        }
    }
    outcome(failures)
}

pub(super) async fn rewind(driver: &dyn Driver, cfg: &SuiteConfig) -> Outcome {
    let mut run = open_or_return!(driver, cfg);
    if run.caps.rewind == Rewind::None {
        let r = match run.session() {
            Ok(s) => s.rewind(UNKNOWN).await,
            Err(e) => Err(e),
        };
        expect_unsupported(&mut run.failures, "rewind", r, "rewind");
        return outcome(run.finish().await);
    }
    run.plain_turn(cfg.plain.clone()).await;
    if let Some(second) = run.plain_turn(cfg.plain.clone()).await
        && let Ok(s) = run.session()
    {
        if let Err(e) = s.rewind(&second).await {
            run.fail(format!("rewind failed: {e}"));
        }
        let r = match run.session() {
            Ok(s) => s.rewind(UNKNOWN).await,
            Err(e) => Err(e),
        };
        expect_error(
            &mut run.failures,
            "rewind to an unknown turn",
            r,
            DriverErrorCode::NotFound,
        );
        run.plain_turn(cfg.plain.clone()).await;
    }
    outcome(run.finish().await)
}

pub(super) async fn resume(driver: &dyn Driver, cfg: &SuiteConfig) -> Outcome {
    let mut run = open_or_return!(driver, cfg);
    if !run.caps.resume {
        run.finish().await;
        return skip("`resume` not declared");
    }
    run.plain_turn(cfg.plain.clone()).await;
    let token = run.ready.resume_token.clone();
    let mut failures = run.finish().await;
    let Some(token) = token else {
        failures.push("`resume` is declared but `ready` has no resume token".into());
        return outcome(failures);
    };
    let mut params = cfg.open.clone();
    params.resume = Some(token);
    match Run::open(driver, cfg, params).await {
        Ok(mut resumed) => {
            resumed.plain_turn(cfg.plain.clone()).await;
            failures.extend(resumed.finish().await);
        }
        Err(e) => failures.push(format!("resuming: {e}")),
    }
    outcome(failures)
}

pub(super) async fn set_config(driver: &dyn Driver, cfg: &SuiteConfig) -> Outcome {
    let mut run = open_or_return!(driver, cfg);
    let caps = run.caps.clone();
    let mut calls: Vec<(String, ConfigValue)> = Vec::new();
    for option in &caps.config {
        let value = match option.kind {
            ConfigOptionKind::Select => option.choices.first().map(|c| c.value.clone()),
            ConfigOptionKind::Boolean => Some(ConfigValue::Bool(false)),
            _ => option.default.clone(),
        };
        if let Some(v) = value {
            calls.push((option.key.clone(), v));
        }
    }
    for mode in &caps.permission_modes {
        calls.push(("permission_mode".into(), mode.as_str().into()));
    }
    for (key, value) in calls {
        let r = match run.session() {
            Ok(s) => s.set_config(&key, value).await,
            Err(e) => Err(e),
        };
        if let Err(e) = r {
            run.fail(format!("set_config `{key}` failed: {e}"));
        }
    }
    let r = match run.session() {
        Ok(s) => {
            s.set_config("conformance.unknown", ConfigValue::Bool(true))
                .await
        }
        Err(e) => Err(e),
    };
    expect_unsupported(
        &mut run.failures,
        "set_config of an unknown key",
        r,
        "config",
    );
    let undeclared = [
        PermissionMode::Ask,
        PermissionMode::AcceptEdits,
        PermissionMode::Plan,
        PermissionMode::Auto,
        PermissionMode::FullAccess,
    ]
    .into_iter()
    .find(|m| !caps.permission_modes.contains(m));
    if let Some(mode) = undeclared {
        let r = match run.session() {
            Ok(s) => s.set_config("permission_mode", mode.as_str().into()).await,
            Err(e) => Err(e),
        };
        expect_unsupported(
            &mut run.failures,
            "set_config of an undeclared permission mode",
            r,
            "permission_mode",
        );
    }
    run.plain_turn(cfg.plain.clone()).await;
    outcome(run.finish().await)
}

pub(super) async fn images(driver: &dyn Driver, cfg: &SuiteConfig) -> Outcome {
    let mut run = open_or_return!(driver, cfg);
    let mut input = cfg.plain.clone();
    input.push(ContentBlock::Image(ImageBlock {
        media_type: "image/png".into(),
        // A 1x1 transparent PNG.
        data: Some(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII="
                .into(),
        ),
        size: None,
    }));
    if run.caps.images {
        run.plain_turn(input).await;
    } else {
        let r = run.start(input).await;
        expect_unsupported(&mut run.failures, "an image without `images`", r, "images");
    }
    outcome(run.finish().await)
}
