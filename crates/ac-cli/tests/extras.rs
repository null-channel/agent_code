//! The web UI directory, `models refresh` from a loopback URL, and the
//! service unit.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

use common::*;

fn http_get(addr: &str, path: &str) -> String {
    let mut s = TcpStream::connect(addr).unwrap();
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    out
}

#[test]
fn serve_web_serves_the_ui_directory() {
    let mut env = Env::new();
    let web = env.root.join("web");
    std::fs::create_dir_all(web.join("assets")).unwrap();
    std::fs::write(web.join("index.html"), "<h1>agentcode</h1>").unwrap();
    std::fs::write(web.join("assets/app.js"), "console.log(1)").unwrap();
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let addr = format!("127.0.0.1:{port}");
    env.serve(&["--listen", &addr, "--web", &s(&web)]);

    let index = http_get(&addr, "/");
    assert!(index.starts_with("HTTP/1.1 200"), "{index}");
    assert!(index.contains("<h1>agentcode</h1>"));
    let js = http_get(&addr, "/assets/app.js");
    assert!(js.contains("text/javascript"), "{js}");
    // Client-side routes get the app.
    assert!(http_get(&addr, "/sessions/123").contains("<h1>agentcode</h1>"));
    // The protocol's own paths still work.
    assert!(http_get(&addr, "/healthz").starts_with("HTTP/1.1 200"));
}

#[test]
fn models_refresh_downloads_from_the_url_given() {
    let env = Env::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = conn.read(&mut buf).unwrap();
        let body = ac_llm::BUNDLED_CATALOG;
        write!(
            conn,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });
    let out = env.run(["models", "refresh", &format!("http://{addr}/models.json")]);
    let text = ok(&out);
    assert!(text.contains("Downloaded a catalog"), "{text}");
    server.join().unwrap();
    let saved = std::fs::read_to_string(env.data.join("agentcode/models.json")).unwrap();
    assert!(ac_llm::Catalog::from_json(&saved).is_ok());

    // A bad URL leaves the file alone and fails.
    let out = env.run(["models", "refresh", "ftp://example.invalid/x"]);
    assert!(!out.status.success());
}

#[test]
fn service_install_prints_a_unit_running_serve() {
    let env = Env::new();
    let unit = ok(&env.run(["service", "install", "--print"]));
    assert!(unit.contains("serve"), "{unit}");
    if cfg!(target_os = "linux") {
        assert!(unit.contains("ExecStart="), "{unit}");
        assert!(unit.contains(&format!("PATH={}", s(&env.bin))), "{unit}");
    }
}
