//! Push an existing, explicitly tagged image via the local Docker Engine.
//! No Docker CLI, login files, credential helpers or registry response in logs.
use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;

use base64::{Engine as _, engine::general_purpose::URL_SAFE};
use reqwest::header::HeaderValue;
use serde::Serialize;
use zeroize::Zeroizing;

use crate::config::deployment::{REGISTRY, RegistryPush};

fn failed() -> io::Error {
    io::Error::other(
        "registry push failed. Check Docker, the local image tag and registry permissions",
    )
}

pub(super) async fn push(push: &RegistryPush, token: &str) -> io::Result<()> {
    let socket = Path::new("/var/run/docker.sock");
    let meta = std::fs::symlink_metadata(socket).map_err(|_| failed())?;
    if !meta.file_type().is_socket() || meta.uid() != 0 {
        return Err(io::Error::other(
            "a root-owned local Docker socket is required",
        ));
    }
    send(socket, push, token).await
}

async fn send(socket: &Path, push: &RegistryPush, token: &str) -> io::Result<()> {
    #[derive(Serialize)]
    struct Auth<'a> {
        username: &'a str,
        password: &'a str,
        serveraddress: &'a str,
    }
    let (image, tag) = push.target().ok_or_else(failed)?;
    let credentials = Zeroizing::new(
        serde_json::to_vec(&Auth {
            username: "agentcode",
            password: token,
            serveraddress: REGISTRY,
        })
        .map_err(|_| failed())?,
    );
    let encoded = Zeroizing::new(URL_SAFE.encode(&*credentials));
    let mut auth = HeaderValue::from_str(&encoded).map_err(|_| failed())?;
    auth.set_sensitive(true);
    let client = reqwest::Client::builder()
        .unix_socket(socket.to_owned())
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| failed())?;
    let mut response = client
        .post(format!(
            "http://localhost/v1.44/images/{image}/push?tag={tag}"
        ))
        .header("X-Registry-Auth", auth)
        .send()
        .await
        .map_err(|_| failed())?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(failed());
    }
    // Docker reports errors inside a 200 stream. Fail closed on a truncated
    // stream, malformed progress records or a missing final push digest.
    let mut line = Vec::new();
    let mut complete = false;
    while let Some(chunk) = response.chunk().await.map_err(|_| failed())? {
        for part in chunk.split_inclusive(|&byte| byte == b'\n') {
            if line.len() + part.len() > 64 * 1024 {
                return Err(failed());
            }
            line.extend_from_slice(part);
            if part.ends_with(b"\n") {
                let item: serde_json::Value =
                    serde_json::from_slice(&line).map_err(|_| failed())?;
                if item.get("error").is_some() || item.get("errorDetail").is_some() {
                    return Err(failed());
                }
                complete |= item
                    .pointer("/aux/Digest")
                    .and_then(|v| v.as_str())
                    .and_then(|d| d.strip_prefix("sha256:"))
                    .is_some_and(|hash| {
                        hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit())
                    });
                line.clear();
            }
        }
    }
    if complete && line.is_empty() {
        Ok(())
    } else {
        Err(failed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::UnixListener;

    #[tokio::test]
    async fn only_local_engine_gets_auth_and_streamed_failures_are_private() {
        let tmp = tempfile::tempdir().unwrap();
        let socket = tmp.path().join("engine");
        let listener = UnixListener::bind(&socket).unwrap();
        let push = RegistryPush {
            secret: "publish".into(),
            image: format!("{REGISTRY}/team/app:v2"),
        };
        for (body, success) in [
            (
                "{\"status\":\"pushing\"}\r\n{\"aux\":{\"Digest\":\"sha256:abcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcdabcd\"}}\r\n",
                true,
            ),
            ("{\"errorDetail\":{\"message\":\"private-token\"}}\n", false),
            ("{\"status\":\"pushing\"}\r\n", false),
        ] {
            let mock = async {
                let (mut conn, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    request.push(conn.read_u8().await.unwrap());
                }
                let text = String::from_utf8(request).unwrap();
                assert!(text.starts_with(&format!(
                    "POST /v1.44/images/{REGISTRY}/team/app/push?tag=v2 "
                )));
                let field = text
                    .lines()
                    .find_map(|l| l.strip_prefix("x-registry-auth: "))
                    .unwrap();
                let auth: serde_json::Value =
                    serde_json::from_slice(&URL_SAFE.decode(field).unwrap()).unwrap();
                assert_eq!(auth["password"], "private-token");
                assert_eq!(auth["serveraddress"], REGISTRY);
                conn.write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            };
            let (result, ()) = tokio::join!(send(&socket, &push, "private-token"), mock);
            assert_eq!(result.is_ok(), success);
            assert!(!format!("{result:?}").contains("private-token"));
        }
    }
}
