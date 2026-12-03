use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;

use super::*;

fn put(dir: &Path, mode: u32) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join(BINARY_NAME);
    std::fs::write(&p, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
    p
}

fn path_of(dirs: &[&Path]) -> OsString {
    std::env::join_paths(dirs).unwrap()
}

#[test]
fn bundled_wins_over_path() {
    let t = tempfile::tempdir().unwrap();
    let app = t.path().join("app");
    let bin = t.path().join("bin");
    let bundled = put(&app, 0o755);
    put(&bin, 0o755);
    let r = find_binary(Some(&app), Some(&path_of(&[&bin])));
    assert_eq!(
        r.found,
        Some(FoundBinary {
            path: bundled,
            source: BinarySource::Bundled
        })
    );
}

#[test]
fn falls_back_to_the_first_executable_on_path() {
    let t = tempfile::tempdir().unwrap();
    let app = t.path().join("app");
    std::fs::create_dir_all(&app).unwrap();
    let a = t.path().join("a");
    let b = t.path().join("b");
    let c = t.path().join("c");
    put(&a, 0o644); // not executable: skipped
    let want = put(&b, 0o755);
    put(&c, 0o755);
    let r = find_binary(Some(&app), Some(&path_of(&[&a, &b, &c])));
    assert_eq!(
        r.found,
        Some(FoundBinary {
            path: want.clone(),
            source: BinarySource::Path
        })
    );
    assert_eq!(
        r.searched,
        vec![app.join(BINARY_NAME), a.join(BINARY_NAME), want]
    );
}

#[test]
fn nothing_found_lists_every_place_tried() {
    let t = tempfile::tempdir().unwrap();
    let app = t.path().join("app");
    let x = t.path().join("x");
    let r = find_binary(Some(&app), Some(&path_of(&[&x, Path::new("relative")])));
    assert_eq!(r.found, None);
    assert_eq!(r.searched, vec![app.join(BINARY_NAME), x.join(BINARY_NAME)]);
}

#[test]
fn a_directory_named_like_the_binary_is_not_it() {
    let t = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(t.path().join(BINARY_NAME)).unwrap();
    let r = find_binary(Some(t.path()), None);
    assert_eq!(r.found, None);
}
