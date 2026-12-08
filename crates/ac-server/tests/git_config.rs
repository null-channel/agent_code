//! The `[projects]` table: defaults, values and strictness.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use ac_server::config::{ConfigError, ConfigPaths, load};

fn paths() -> (tempfile::TempDir, ConfigPaths) {
    let tmp = tempfile::tempdir().unwrap();
    let paths = ConfigPaths {
        config_dir: tmp.path().join("config"),
        data_dir: tmp.path().join("data"),
    };
    std::fs::create_dir_all(&paths.config_dir).unwrap();
    (tmp, paths)
}

#[test]
fn projects_defaults_values_and_unknown_keys() {
    let (_tmp, p) = paths();
    let c = load(p.clone()).unwrap();
    let d = &c.server.limits.projects;
    assert_eq!(
        (d.dir.as_str(), d.gh.as_str(), d.fetch),
        ("~/code", "gh", true)
    );

    std::fs::write(
        p.config_file(),
        "[projects]\ndir = \"/srv/code\"\ngh = \"/opt/gh/bin/gh\"\nfetch = false\n",
    )
    .unwrap();
    let c = load(p.clone()).unwrap();
    let d = &c.server.limits.projects;
    assert_eq!(
        (d.dir.as_str(), d.gh.as_str(), d.fetch),
        ("/srv/code", "/opt/gh/bin/gh", false)
    );

    std::fs::write(p.config_file(), "[projects]\ntoken = \"x\"\n").unwrap();
    let e = load(p.clone()).unwrap_err();
    assert!(
        matches!(&e, ConfigError::UnknownKey { key, .. } if key == "projects.token"),
        "{e}"
    );
    for bad in ["dir = \"code\"", "fetch = \"yes\"", "gh = \"\"", "dir = 3"] {
        std::fs::write(p.config_file(), format!("[projects]\n{bad}\n")).unwrap();
        let e = load(p.clone()).unwrap_err();
        assert!(e.to_string().contains("projects."), "{bad}: {e}");
    }
}
