//! The command list, `build.rs` and the capability file agree, and nothing
//! that talks to the network is configured.

use super::COMMANDS;

#[test]
fn every_command_is_allowed_for_the_main_window_and_nothing_else_is() {
    let text = include_str!("../capabilities/default.json");
    let cap: serde_json::Value = serde_json::from_str(text).unwrap();
    assert_eq!(cap["windows"], serde_json::json!(["main"]));
    let perms: Vec<&str> = cap["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    let mut want: Vec<String> = COMMANDS
        .iter()
        .map(|c| format!("allow-{}", c.replace('_', "-")))
        .collect();
    // Of Tauri's own APIs, only listening to events (a clicked notification).
    want.insert(0, "core:event:allow-unlisten".to_owned());
    want.insert(0, "core:event:allow-listen".to_owned());
    assert_eq!(perms, want);
    let build = include_str!("../build.rs");
    for c in COMMANDS {
        assert!(
            build.contains(&format!("\"{c}\"")),
            "build.rs does not list {c}"
        );
    }
}

#[test]
fn the_content_security_policy_allows_no_remote_content_and_no_inline_code() {
    let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    let csp = conf["app"]["security"]["csp"].as_object().unwrap();
    for (directive, value) in csp {
        let value = value.as_str().unwrap();
        assert!(!value.contains("unsafe"), "{directive}: {value}");
        assert!(!value.contains("http"), "{directive}: {value}");
        assert!(!value.contains('*'), "{directive}: {value}");
    }
    assert_eq!(csp["script-src"], "'self'");
    assert_eq!(csp["default-src"], "'self'");
    // WebSocket servers are the only network destinations, and the page
    // reaches only those in its list.
    assert_eq!(csp["connect-src"], "ipc: ws: wss:");
    assert_eq!(conf["app"]["withGlobalTauri"], false);
}

#[test]
fn no_update_or_network_plugins_are_configured() {
    let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    assert_eq!(conf["plugins"], serde_json::json!({}));
    assert!(conf["bundle"].get("createUpdaterArtifacts").is_none());
}
