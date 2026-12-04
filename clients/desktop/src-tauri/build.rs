// Generates the Tauri context and a permission for each of the app's own
// commands (`allow-<command>`), so the capability file can list exactly the
// ones the main window may call. Keep in step with `COMMANDS` in src/lib.rs.

const COMMANDS: &[&str] = &[
    "desktop_info",
    "servers_load",
    "servers_save",
    "settings_load",
    "settings_set",
    "link_open",
    "link_send",
    "link_close",
    "notify",
    "set_attention",
    "open_link",
    "local_server_outdated",
    "local_server_restart",
];

fn main() {
    let attributes = tauri_build::Attributes::new()
        .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS));
    if let Err(e) = tauri_build::try_build(attributes) {
        eprintln!("tauri build step failed: {e:#}");
        std::process::exit(1);
    }
}
