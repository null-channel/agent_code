//! Downloading a catalog from a URL the caller supplies. Nothing in this
//! crate calls this on its own.

use std::path::Path;
use std::time::Duration;

use futures::StreamExt;
use url::Url;

use super::{Catalog, CatalogError};

/// Largest catalog accepted, in bytes.
const MAX_BYTES: usize = 4 * 1024 * 1024;

/// Download a catalog from `url`, validate it, and write it to `dest`
/// (atomically: a temporary file next to it, then a rename). On any error
/// `dest` is left untouched.
pub async fn download_catalog(url: &Url, dest: &Path) -> Result<Catalog, CatalogError> {
    if !matches!(url.scheme(), "https" | "http") {
        return Err(CatalogError::Download(format!(
            "unsupported URL scheme {:?}",
            url.scheme()
        )));
    }
    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(60));
    if crate::http::is_loopback(url) {
        builder = builder.no_proxy();
    }
    let client = builder
        .build()
        .map_err(|e| CatalogError::Download(e.to_string()))?;
    let resp = client
        .get(url.clone())
        .send()
        .await
        .map_err(|e| CatalogError::Download(e.without_url().to_string()))?;
    if !resp.status().is_success() {
        return Err(CatalogError::Download(format!(
            "HTTP {}",
            resp.status().as_u16()
        )));
    }
    let mut body = Vec::new();
    let mut chunks = resp.bytes_stream();
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(|e| CatalogError::Download(e.without_url().to_string()))?;
        if body.len() + chunk.len() > MAX_BYTES {
            return Err(CatalogError::Download(format!(
                "catalog is larger than {MAX_BYTES} bytes"
            )));
        }
        body.extend_from_slice(&chunk);
    }
    let text = String::from_utf8(body)
        .map_err(|_| CatalogError::Parse("catalog is not UTF-8".to_owned()))?;
    let catalog = Catalog::from_json(&text)?;

    let file_name = dest
        .file_name()
        .ok_or_else(|| CatalogError::Io(format!("{} is not a file path", dest.display())))?;
    let mut tmp_name = file_name.to_os_string();
    tmp_name.push(".download");
    let tmp = dest.with_file_name(tmp_name);
    let io = |e: std::io::Error| CatalogError::Io(e.to_string());
    tokio::fs::write(&tmp, text.as_bytes()).await.map_err(io)?;
    if let Err(e) = tokio::fs::rename(&tmp, dest).await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(io(e));
    }
    Ok(catalog)
}
