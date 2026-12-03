use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};

use super::*;

/// A credential store in memory that can be told to fail.
#[derive(Clone, Default)]
struct FakeKeychain {
    entries: Arc<Mutex<HashMap<String, String>>>,
    broken: Arc<Mutex<bool>>,
}

impl FakeKeychain {
    fn check(&self) -> Result<(), String> {
        if *self.broken.lock().unwrap() {
            Err("the Secret Service is locked".into())
        } else {
            Ok(())
        }
    }
    fn break_it(&self, broken: bool) {
        *self.broken.lock().unwrap() = broken;
    }
    fn get_raw(&self, id: &str) -> Option<String> {
        self.entries.lock().unwrap().get(id).cloned()
    }
}

impl Keychain for FakeKeychain {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        self.check()?;
        Ok(self.entries.lock().unwrap().get(account).cloned())
    }
    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        self.check()?;
        self.entries
            .lock()
            .unwrap()
            .insert(account.into(), secret.into());
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), String> {
        self.check()?;
        self.entries.lock().unwrap().remove(account);
        Ok(())
    }
}

fn server(id: &str, url: &str, token: Option<&str>) -> SavedServer {
    SavedServer {
        id: id.into(),
        name: format!("name of {id}"),
        url: url.into(),
        token: token.map(Into::into),
    }
}

fn mode(p: &std::path::Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
fn the_list_round_trips_and_tokens_stay_out_of_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let keychain = FakeKeychain::default();
    let store = ServerStore::new(
        data.join("servers.json"),
        Secrets::new(Some(Box::new(keychain.clone())), data.join("tokens.json")),
    );
    assert_eq!(store.load().unwrap(), ServersState::default());

    let state = ServersState {
        servers: vec![
            server("local", "agentcode-local:", None),
            server("s_1", "wss://devbox:7433/ws", Some("act_secret1")),
            server("s_2", "ssh://lab", None),
        ],
        current_id: Some("s_1".into()),
    };
    store.save(&state).unwrap();

    let text = std::fs::read_to_string(data.join("servers.json")).unwrap();
    assert!(!text.contains("act_secret1"), "{text}");
    assert!(text.contains("wss://devbox:7433/ws"));
    assert_eq!(mode(&data.join("servers.json")), 0o600);
    assert_eq!(mode(&data), 0o700);
    assert_eq!(keychain.get_raw("s_1").as_deref(), Some("act_secret1"));
    assert!(!data.join("tokens.json").exists());

    // A fresh store (the next launch) reads the same list back.
    let again = ServerStore::new(
        data.join("servers.json"),
        Secrets::new(Some(Box::new(keychain.clone())), data.join("tokens.json")),
    );
    assert_eq!(again.load().unwrap(), state);
}

#[test]
fn removing_a_server_or_its_token_deletes_the_token() {
    let dir = tempfile::tempdir().unwrap();
    let keychain = FakeKeychain::default();
    let store = ServerStore::new(
        dir.path().join("servers.json"),
        Secrets::new(
            Some(Box::new(keychain.clone())),
            dir.path().join("tokens.json"),
        ),
    );
    store
        .save(&ServersState {
            servers: vec![
                server("a", "ws://a/ws", Some("ta")),
                server("b", "ws://b/ws", Some("tb")),
            ],
            current_id: Some("a".into()),
        })
        .unwrap();
    store
        .save(&ServersState {
            servers: vec![server("a", "ws://a/ws", None)],
            current_id: Some("a".into()),
        })
        .unwrap();
    assert_eq!(keychain.get_raw("a"), None);
    assert_eq!(keychain.get_raw("b"), None);
    // An empty token is no token.
    store
        .save(&ServersState {
            servers: vec![server("a", "ws://a/ws", Some(""))],
            current_id: None,
        })
        .unwrap();
    assert_eq!(keychain.get_raw("a"), None);
    assert_eq!(store.load().unwrap().servers[0].token, None);
}

#[test]
fn without_a_credential_store_tokens_go_to_a_private_file() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let secrets = Secrets::new(None, data.join("tokens.json"));
    assert_eq!(secrets.preferred(), SecretStoreKind::File);
    let store = ServerStore::new(data.join("servers.json"), secrets);
    let state = ServersState {
        servers: vec![server("s_1", "wss://x/ws", Some("act_file"))],
        current_id: None,
    };
    store.save(&state).unwrap();
    let tokens = data.join("tokens.json");
    assert_eq!(mode(&tokens), 0o600);
    assert!(
        std::fs::read_to_string(&tokens)
            .unwrap()
            .contains("act_file")
    );
    assert!(
        !std::fs::read_to_string(data.join("servers.json"))
            .unwrap()
            .contains("act_file")
    );
    assert_eq!(store.load().unwrap(), state);

    // Removing the last token removes the file.
    store
        .save(&ServersState {
            servers: vec![server("s_1", "wss://x/ws", None)],
            current_id: None,
        })
        .unwrap();
    assert!(!tokens.exists());
}

#[test]
fn a_failing_credential_store_falls_back_to_the_file_and_recovers() {
    let dir = tempfile::tempdir().unwrap();
    let keychain = FakeKeychain::default();
    let secrets = Secrets::new(
        Some(Box::new(keychain.clone())),
        dir.path().join("tokens.json"),
    );

    keychain.break_it(true);
    assert_eq!(secrets.set("a", "t1").unwrap(), SecretStoreKind::File);
    assert_eq!(secrets.get("a").unwrap().as_deref(), Some("t1"));

    // Once the store works again, a write moves the token there and out of
    // the file.
    keychain.break_it(false);
    assert_eq!(secrets.set("a", "t2").unwrap(), SecretStoreKind::Keychain);
    assert_eq!(keychain.get_raw("a").as_deref(), Some("t2"));
    assert!(!dir.path().join("tokens.json").exists());
    assert_eq!(secrets.get("a").unwrap().as_deref(), Some("t2"));

    secrets.delete("a").unwrap();
    assert_eq!(secrets.get("a").unwrap(), None);
}

#[test]
fn a_broken_list_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let store = ServerStore::new(
        dir.path().join("servers.json"),
        Secrets::new(None, dir.path().join("t.json")),
    );
    let dup = ServersState {
        servers: vec![
            server("a", "ws://a/ws", None),
            server("a", "ws://b/ws", None),
        ],
        current_id: None,
    };
    assert!(matches!(store.save(&dup), Err(StoreError::Invalid(_))));
    let long = ServersState {
        servers: vec![server("a", &"x".repeat(10_000), None)],
        current_id: None,
    };
    assert!(matches!(store.save(&long), Err(StoreError::Invalid(_))));

    std::fs::write(dir.path().join("servers.json"), "{ not json").unwrap();
    assert!(matches!(store.load(), Err(StoreError::Corrupt { .. })));
}

#[test]
fn the_web_view_shape_is_camel_case_with_optional_tokens() {
    let state: ServersState = serde_json::from_value(serde_json::json!({
        "servers": [{ "id": "a", "name": "A", "url": "ws://a/ws" }],
        "currentId": "a"
    }))
    .unwrap();
    assert_eq!(state.current_id.as_deref(), Some("a"));
    assert_eq!(state.servers[0].token, None);
    let back = serde_json::to_value(&state).unwrap();
    assert_eq!(back["servers"][0].get("token"), None);
}

#[test]
fn settings_are_kept_privately() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let settings = Settings::new(file.clone());
    assert!(settings.load().unwrap().is_empty());
    settings.set("agentcode.web.theme", Some("dark")).unwrap();
    settings.set("other", Some("1")).unwrap();
    assert_eq!(mode(&file), 0o600);
    settings.set("other", None).unwrap();
    let all = Settings::new(file).load().unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(
        all.get("agentcode.web.theme").map(String::as_str),
        Some("dark")
    );
    assert!(settings.set("big", Some(&"x".repeat(300 * 1024))).is_err());
}
