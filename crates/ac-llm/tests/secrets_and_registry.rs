//! Keys never show up in Debug output, errors or logs; key files must be
//! private; the registry resolves `provider/model` ids.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::BTreeMap;
use std::io::Write;
use std::sync::{Arc, Mutex};

use ac_llm::{
    ApiKey, ApiKeySource, LlmError, Message, ModelRequest, ProviderConfig, ProviderKind, Registry,
    SecretError,
};
use common::{Reply, serve};

const KEY: &str = "sk-ant-api03-TOPSECRET-0123456789";
const HEADER_SECRET: &str = "hdr-TOPSECRET-value";

fn key_file(dir: &std::path::Path, mode: u32) -> std::path::PathBuf {
    let path = dir.join(format!("key-{mode:o}"));
    std::fs::write(&path, format!("{KEY}\n")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    path
}

#[test]
fn api_key_debug_is_redacted() {
    let k = ApiKey::new(KEY);
    let s = format!("{k:?}");
    assert!(!s.contains(KEY) && !s.contains("TOPSECRET"), "{s}");
}

#[cfg(unix)]
#[test]
fn key_files_must_be_private() {
    let dir = tempfile::tempdir().unwrap();
    for mode in [0o644, 0o640, 0o604, 0o660] {
        let p = key_file(dir.path(), mode);
        let err = ApiKeySource::File(p).load().unwrap_err();
        assert!(
            matches!(err, SecretError::TooPermissive { .. }),
            "{mode:o}: {err:?}"
        );
        assert!(!err.to_string().contains("TOPSECRET"));
    }
    let ok = ApiKeySource::File(key_file(dir.path(), 0o600))
        .load()
        .unwrap();
    assert_eq!(ok, ApiKey::new(KEY));
    assert!(
        ApiKeySource::File(key_file(dir.path(), 0o400))
            .load()
            .is_ok()
    );

    let missing = ApiKeySource::File(dir.path().join("nope"))
        .load()
        .unwrap_err();
    assert!(matches!(missing, SecretError::Unreadable { .. }));
    let empty = dir.path().join("empty");
    std::fs::write(&empty, "\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&empty, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    assert!(matches!(
        ApiKeySource::File(empty).load(),
        Err(SecretError::Empty(_))
    ));
}

#[test]
fn missing_env_var_is_reported_by_name() {
    let err = ApiKeySource::Env("AC_LLM_TEST_SURELY_UNSET_VAR".into())
        .load()
        .unwrap_err();
    assert_eq!(
        err,
        SecretError::EnvMissing("AC_LLM_TEST_SURELY_UNSET_VAR".into())
    );
}

fn toml_config(key_path: &std::path::Path, base: &str) -> BTreeMap<String, ProviderConfig> {
    let text = format!(
        r#"
[anthropic]
kind = "anthropic"
base_url = "{base}"
api_key = {{ file = "{}" }}
headers = {{ "x-extra" = "{HEADER_SECRET}" }}
[anthropic.options]
refusal_fallback = false

[local]
kind = "openai_compatible"
base_url = "http://127.0.0.1:9/v1"
[local.options]
stream_usage = false

[oa]
kind = "openai"
api_key = {{ env = "AC_LLM_TEST_SURELY_UNSET_VAR" }}
"#,
        key_path.display()
    );
    toml::from_str(&text).unwrap()
}

#[cfg(unix)]
#[test]
fn config_from_toml_and_debug_hides_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let cfgs = toml_config(&key_file(dir.path(), 0o600), "http://127.0.0.1:9");
    assert_eq!(cfgs["anthropic"].kind, ProviderKind::Anthropic);
    assert_eq!(cfgs["anthropic"].options.refusal_fallback, Some(false));
    assert_eq!(
        cfgs["oa"].api_key,
        Some(ApiKeySource::Env("AC_LLM_TEST_SURELY_UNSET_VAR".into()))
    );
    let dbg = format!("{cfgs:?}");
    assert!(!dbg.contains(HEADER_SECRET), "{dbg}");
    assert!(dbg.contains("x-extra"));

    // A provider whose key is missing fails the whole registry, naming the
    // provider and the variable, never a value.
    let err = Registry::from_config(&cfgs).unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("oa") && msg.contains("AC_LLM_TEST_SURELY_UNSET_VAR"),
        "{msg}"
    );

    let bad: Result<ProviderConfig, _> = toml::from_str("kind = \"anthropic\"\nunknown = 1\n");
    assert!(bad.is_err(), "unknown fields are rejected");
}

#[cfg(unix)]
#[test]
fn registry_resolves_ids() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfgs = toml_config(&key_file(dir.path(), 0o600), "http://127.0.0.1:9");
    cfgs.remove("oa");
    let reg = Registry::from_config(&cfgs).unwrap();
    let r = reg.resolve("anthropic/claude-opus-5-5").unwrap();
    assert_eq!(r.kind, ProviderKind::Anthropic);
    assert_eq!(r.model, "claude-opus-5-5");
    let r = reg.resolve("local/qwen/qwen3-coder:30b").unwrap();
    assert_eq!(r.model, "qwen/qwen3-coder:30b");
    assert!(matches!(reg.resolve("nope/x"), Err(LlmError::Config(_))));
    assert!(matches!(reg.resolve("no-slash"), Err(LlmError::Config(_))));
    // A configured provider by name, without a model id.
    assert!(reg.provider("anthropic").is_some());
    assert_eq!(reg.kind("anthropic"), Some(ProviderKind::Anthropic));
    assert!(reg.provider("nope").is_none());
    assert_eq!(reg.kind("nope"), None);
    assert!(reg.provider("anthropic/claude-opus-5-5").is_none());
    assert_eq!(
        reg.catalog_key("anthropic/claude-opus-5-5").as_deref(),
        Some("anthropic/claude-opus-5-5")
    );
    assert_eq!(
        reg.catalog_key("local/openai/gpt-6.2-sol").as_deref(),
        Some("openai/gpt-6.2-sol")
    );
    assert_eq!(reg.catalog_key("local/llama3.3"), None);
    let dbg = format!("{reg:?} {r:?}");
    assert!(!dbg.contains("TOPSECRET"), "{dbg}");

    // Too-permissive key file refuses the provider.
    let cfgs = toml_config(&key_file(dir.path(), 0o644), "http://127.0.0.1:9");
    let err = Registry::from_config(&cfgs).unwrap_err().to_string();
    assert!(err.contains("chmod 600"), "{err}");
}

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(unix)]
#[tokio::test]
async fn keys_never_reach_logs_or_errors() {
    let captured = Captured::default();
    let sink = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || sink.clone())
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let dir = tempfile::tempdir().unwrap();
    let mock = serve(vec![Reply::json(
        401,
        r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#,
    )])
    .await;
    let mut cfgs = toml_config(&key_file(dir.path(), 0o600), &mock.base);
    cfgs.remove("oa");
    let reg = Registry::from_config(&cfgs).unwrap();
    let r = reg.resolve("anthropic/claude-opus-5-5").unwrap();
    let err = r
        .provider
        .stream(ModelRequest::new(
            r.model.clone(),
            vec![Message::user_text("hi")],
        ))
        .await
        .unwrap_err();
    assert!(matches!(err, LlmError::Authentication(_)));
    // The key and the header value did reach the server...
    let sent = mock.last();
    assert_eq!(sent.headers["x-api-key"], KEY);
    assert_eq!(sent.headers["x-extra"], HEADER_SECRET);
    // ...but not the logs, the error, or any Debug output.
    let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    assert!(
        logs.contains("anthropic: sending messages request"),
        "logging was captured: {logs}"
    );
    for text in [logs, format!("{err:?} {err}"), format!("{reg:?}")] {
        assert!(!text.contains("TOPSECRET"), "{text}");
    }
}
