//! Records when the program was built, as seconds since the Unix epoch in
//! `AGENTCODE_BUILT_AT` (see `src/build_time.rs`). The server reports it,
//! so a program that can start a server can tell that the one running was
//! built before it.
//!
//! The time is taken again whenever a source file of any crate in the
//! workspace or the lockfile changes: the program is what all of them make,
//! and two programs that differ must not report the same time.
//! `SOURCE_DATE_EPOCH`, when set, is used instead of the clock, for builds
//! that must come out the same twice.

use std::time::{SystemTime, UNIX_EPOCH};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=..");
    println!("cargo:rerun-if-changed=../../Cargo.lock");
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let fixed = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok());
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs());
    // An empty value says "unknown"; the program then reports no build time.
    let value = fixed.or(now).map(|s| s.to_string()).unwrap_or_default();
    println!("cargo:rustc-env=AGENTCODE_BUILT_AT={value}");
}
