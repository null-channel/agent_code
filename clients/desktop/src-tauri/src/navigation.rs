//! Keeps the window on the app's own page.
//!
//! The capability file grants commands only to the app's own origin, so a page
//! from elsewhere could call nothing; but without this guard the window itself
//! could still be sent elsewhere (`location.href = "https://…"` from a script,
//! a link without a target, a dropped URL) and show a remote page in the app's
//! frame, with no way back. Every navigation of every webview is checked here:
//! only the app's page (and in `tauri dev` the dev server's) may load.
//! Links in agent output open in a new window, which Tauri refuses by default.

use tauri::plugin::TauriPlugin;
use tauri::{Runtime, Url};

/// Whether `url` is the app's own page: `tauri://localhost` (Linux, macOS),
/// `http(s)://tauri.localhost` (Windows), or the origin of `dev` (the dev
/// server, only under `tauri dev`).
pub fn is_app_page(url: &Url, dev: Option<&Url>) -> bool {
    let app = match url.scheme() {
        "tauri" => url.host_str() == Some("localhost") && url.port().is_none(),
        "http" | "https" => url.host_str() == Some("tauri.localhost") && url.port().is_none(),
        _ => false,
    };
    app || dev.is_some_and(|d| {
        d.scheme() == url.scheme()
            && d.host_str() == url.host_str()
            && d.port_or_known_default() == url.port_or_known_default()
    })
}

/// The guard, as a plugin so it applies to every webview. `dev` is the dev
/// server's address when running under `tauri dev`.
pub fn guard<R: Runtime>(dev: Option<Url>) -> TauriPlugin<R> {
    tauri::plugin::Builder::new("navigation-guard")
        .on_navigation(move |_webview, url| {
            let ok = is_app_page(url, dev.as_ref());
            if !ok {
                tracing::warn!(%url, "refused to leave the app's page");
            }
            ok
        })
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn the_app_page_and_its_routes_are_allowed() {
        for ok in [
            "tauri://localhost/",
            "tauri://localhost/index.html",
            "tauri://localhost/#/s/abc",
            "http://tauri.localhost/#/usage",
        ] {
            assert!(is_app_page(&url(ok), None), "{ok}");
        }
    }

    #[test]
    fn anything_else_is_refused() {
        for bad in [
            "http://127.0.0.1:18765/",
            "https://example.com/",
            "http://localhost:5174/",
            "tauri://evil/",
            "tauri://localhost:8080/",
            "http://tauri.localhost.example.com/",
            "http://tauri.localhost:1234/",
            "file:///etc/passwd",
            "data:text/html,<p>hi</p>",
            "about:blank",
            "javascript:alert(1)",
        ] {
            assert!(!is_app_page(&url(bad), None), "{bad}");
        }
    }

    #[test]
    fn the_dev_server_only_under_tauri_dev() {
        let dev = url("http://localhost:5174");
        assert!(is_app_page(&url("http://localhost:5174/#/x"), Some(&dev)));
        assert!(!is_app_page(&url("http://localhost:5175/"), Some(&dev)));
        assert!(!is_app_page(&url("https://localhost:5174/"), Some(&dev)));
        assert!(!is_app_page(&url("http://localhost:5174/"), None));
    }
}
