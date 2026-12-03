//! `models refresh URL`: download a model catalog the user names.
//!
//! Nothing fetches the catalog automatically (architecture.md section 7).
//! The catalog is checked, then written to `models.json` in the data
//! directory; the server lays it over the bundled catalog from its next
//! start.

use ac_server::config::load;
use serde_json::json;

use super::Ctx;
use crate::cli::ModelsCommand;
use crate::error::{CliError, CliResult};
use crate::output::{print_json, println_out};
use crate::paths::{catalog_file, create_private_dir};

/// `agentcode models ...`.
pub async fn models(ctx: &Ctx, cmd: ModelsCommand) -> CliResult {
    let ModelsCommand::Refresh { url } = cmd;
    let parsed = url::Url::parse(&url).map_err(|e| CliError::new(format!("`{url}`: {e}")))?;
    let data_dir = data_dir(ctx);
    create_private_dir(&data_dir)
        .map_err(|e| CliError::new(format!("{}: {e}", data_dir.display())))?;
    let dest = catalog_file(&data_dir);
    let catalog = ac_llm::download_catalog(&parsed, &dest)
        .await
        .map_err(|e| CliError::new(format!("the catalog was not updated: {e}")))?;
    let count = catalog.models.len();
    if ctx.json() {
        return print_json(&json!({"models": count, "file": dest}));
    }
    println_out(&format!(
        "Downloaded a catalog of {count} models to {}. A running server uses it after it restarts.",
        dest.display()
    ))
}

/// The data directory, as configuration sets it.
fn data_dir(ctx: &Ctx) -> std::path::PathBuf {
    load(ctx.dirs.config_paths(), None)
        .map(|c| c.paths.data_dir)
        .unwrap_or_else(|_| ctx.dirs.data_dir.clone())
}
