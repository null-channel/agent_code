//! The command list, `build.rs` and the capability file agree, nothing that
//! talks to the network is configured, the page can reach no network itself,
//! and the data directory is private before the window opens.

use std::os::unix::fs::PermissionsExt;

use super::{COMMANDS, make_private_dir};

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
    // Tauri's zoom shortcuts need permission to set the webview zoom.
    want.insert(0, "core:webview:allow-set-webview-zoom".to_owned());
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
    // The page reaches no network itself: every server, WebSocket ones
    // included, through the shell (`server_check`).
    assert_eq!(csp["connect-src"], "ipc:");
    assert_eq!(conf["app"]["withGlobalTauri"], false);
    // Under `tauri dev` the same, plus the dev server's own WebSocket.
    let dev = conf["app"]["security"]["devCsp"].as_object().unwrap();
    for (directive, value) in csp {
        if directive != "connect-src" {
            assert_eq!(&dev[directive], value, "{directive}");
        }
    }
    assert_eq!(dev["connect-src"], "ipc: ws://localhost:5174");
    assert_eq!(dev.len(), csp.len());
}

#[test]
fn the_window_is_opened_by_the_app_after_its_data_directory_is_private() {
    let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    let windows = conf["app"]["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0]["label"], "main");
    // Tauri would open it, and create the directory 0755, before `setup`.
    assert_eq!(windows[0]["create"], false);
    let lib = include_str!("lib.rs");
    let private = lib.find("make_private_dir(&data_dir)").unwrap();
    let window = lib.find("WebviewWindowBuilder::from_config").unwrap();
    assert!(private < window);
}

fn mode(p: &std::path::Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
fn the_data_directory_is_made_private() {
    let dir = tempfile::tempdir().unwrap();
    // New, with its parents.
    let new = dir.path().join("share").join("dev.agentcode.desktop");
    make_private_dir(&new).unwrap();
    assert_eq!(mode(&new), 0o700);
    // Left open by an earlier version: narrowed, its contents kept.
    let old = dir.path().join("old");
    std::fs::create_dir(&old).unwrap();
    std::fs::write(old.join("servers.json"), "{}").unwrap();
    std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o755)).unwrap();
    make_private_dir(&old).unwrap();
    assert_eq!(mode(&old), 0o700);
    assert!(old.join("servers.json").exists());
    // Already private: unchanged.
    make_private_dir(&old).unwrap();
    assert_eq!(mode(&old), 0o700);
    // A link someone put in its place is not followed and changed.
    let target = dir.path().join("elsewhere");
    std::fs::create_dir(&target).unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    make_private_dir(&link).unwrap();
    assert_eq!(mode(&target), 0o755);
}

#[test]
fn no_update_or_network_plugins_are_configured() {
    let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    assert_eq!(conf["plugins"], serde_json::json!({}));
    assert!(conf["bundle"].get("createUpdaterArtifacts").is_none());
}
