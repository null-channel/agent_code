// Cargo reports the base profile, including for custom profiles. Keep the
// probes out of release builds even if debug assertions are enabled.
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-check-cfg=cfg(server_profiling)");
    if cfg!(feature = "profiling") && std::env::var("PROFILE").as_deref() == Ok("debug") {
        println!("cargo::rustc-cfg=server_profiling");
    }
}
