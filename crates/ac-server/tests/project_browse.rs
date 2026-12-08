//! `project/browse` over a temporary tree that stands in for the home
//! directory: `~`, splitting what was typed, matching, child directories
//! only, sorting, `limit`, `truncated`, `git`, unreadable directories, and
//! the bounds on how much one call reads and how long it takes.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use ac_protocol::ErrorCode;
use ac_protocol::methods::{ProjectBrowse, ProjectBrowseParams, ProjectBrowseResult};
use ac_server::Limits;
use ac_server::testing::{TestClient, TestServer};

struct Home {
    _dir: tempfile::TempDir,
    path: PathBuf,
}

impl Home {
    /// `Alpha/` (a git repository), `alpine/`, `beta/`, `.hidden/`,
    /// `apple.txt`, `alink` (a link to `Alpha`) and `abroken` (a link to
    /// nothing).
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap();
        for d in ["Alpha/.git", "alpine/src", "beta", ".hidden"] {
            std::fs::create_dir_all(path.join(d)).unwrap();
        }
        std::fs::write(path.join("apple.txt"), "").unwrap();
        std::os::unix::fs::symlink(path.join("Alpha"), path.join("alink")).unwrap();
        std::os::unix::fs::symlink(path.join("gone"), path.join("abroken")).unwrap();
        Self { _dir: dir, path }
    }

    fn s(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }

    fn many(&self, sub: &str, n: usize) -> String {
        for i in 0..n {
            std::fs::create_dir_all(self.path.join(sub).join(format!("d{i:03}"))).unwrap();
        }
        format!("{}/{sub}/", self.s())
    }
}

async fn server(home: &Home, limits: Option<Limits>) -> (TestServer, TestClient) {
    let mut b = TestServer::builder().home_dir(home.s());
    if let Some(l) = limits {
        b = b.limits(l);
    }
    let ts = b.start().await.unwrap();
    let c = ts.client().await.unwrap();
    (ts, c)
}

async fn browse(c: &mut TestClient, path: &str, limit: Option<u32>) -> ProjectBrowseResult {
    c.call::<ProjectBrowse>(ProjectBrowseParams {
        machine_id: None,
        path: path.to_owned(),
        limit,
    })
    .await
    .unwrap()
}

fn names(r: &ProjectBrowseResult) -> Vec<&str> {
    r.entries.iter().map(|e| e.name.as_str()).collect()
}

#[tokio::test]
async fn the_home_directory_lists_child_directories_by_name() {
    let home = Home::new();
    let (_ts, mut c) = server(&home, None).await;
    for typed in ["", "~", "~/"] {
        let r = browse(&mut c, typed, None).await;
        assert_eq!(r.directory, format!("{}/", home.s()), "{typed:?}");
        // No file, no broken link, nothing hidden; a link to a directory
        // counts.
        assert_eq!(names(&r), ["Alpha", "alink", "alpine", "beta"], "{typed:?}");
        assert!(!r.truncated);
    }
    let r = browse(&mut c, "~/", None).await;
    let alpha = &r.entries[0];
    assert_eq!(alpha.path, format!("{}/Alpha", home.s()));
    assert!(alpha.git);
    assert!(!r.entries[2].git, "alpine has no .git");
    assert!(r.entries.iter().all(|e| !e.path.ends_with('/')));

    // The same directory typed absolutely.
    let abs = browse(&mut c, &format!("{}/", home.s()), None).await;
    assert_eq!(abs, r);
}

#[tokio::test]
async fn the_typed_name_is_matched_ignoring_case_unless_it_has_a_capital() {
    let home = Home::new();
    let (_ts, mut c) = server(&home, None).await;
    let r = browse(&mut c, "~/al", None).await;
    assert_eq!(r.directory, format!("{}/", home.s()));
    assert_eq!(names(&r), ["Alpha", "alink", "alpine"]);
    assert_eq!(
        names(&browse(&mut c, "~/AL", None).await),
        Vec::<&str>::new()
    );
    assert_eq!(names(&browse(&mut c, "~/Al", None).await), ["Alpha"]);
    assert_eq!(
        names(&browse(&mut c, "~/alp", None).await),
        ["Alpha", "alpine"]
    );
    // Hidden names only when what was typed begins with `.`.
    assert_eq!(names(&browse(&mut c, "~/.", None).await), [".hidden"]);
    assert_eq!(
        names(&browse(&mut c, "~/.H", None).await),
        Vec::<&str>::new()
    );
    // A deeper level.
    let r = browse(&mut c, "~/alpine/s", None).await;
    assert_eq!(r.directory, format!("{}/alpine/", home.s()));
    assert_eq!(names(&r), ["src"]);
    assert_eq!(r.entries[0].path, format!("{}/alpine/src", home.s()));
    // Through the link.
    assert_eq!(names(&browse(&mut c, "~/alink/.", None).await), [".git"]);
}

#[tokio::test]
async fn what_cannot_be_read_gives_no_entries_and_bad_paths_are_invalid() {
    let home = Home::new();
    let (_ts, mut c) = server(&home, None).await;
    for typed in [
        format!("{}/missing/", home.s()),
        format!("{}/missing/x", home.s()),
        format!("{}/apple.txt/", home.s()),
        format!("{}/abroken/", home.s()),
    ] {
        let r = browse(&mut c, &typed, None).await;
        assert!(r.entries.is_empty() && !r.truncated, "{typed}");
    }
    let r = browse(&mut c, "~/missing/x", None).await;
    assert_eq!(r.directory, format!("{}/missing/", home.s()));

    for bad in ["code", "./x", "~bob", "~bob/code"] {
        let err = c
            .call::<ProjectBrowse>(ProjectBrowseParams {
                machine_id: None,
                path: bad.into(),
                limit: None,
            })
            .await
            .unwrap_err();
        assert_eq!(err.rpc().unwrap().code, ErrorCode::INVALID_PARAMS, "{bad}");
    }
}

#[tokio::test]
async fn a_directory_without_read_permission_gives_no_entries() {
    use std::os::unix::fs::PermissionsExt;
    let home = Home::new();
    let locked = home.path.join("locked");
    std::fs::create_dir_all(locked.join("inside")).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let readable_anyway = std::fs::read_dir(&locked).is_ok(); // running as root
    let (_ts, mut c) = server(&home, None).await;
    let r = browse(&mut c, "~/locked/", None).await;
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    if !readable_anyway {
        assert!(r.entries.is_empty() && !r.truncated);
    }
}

#[tokio::test]
async fn limit_defaults_to_fifty_reads_at_most_two_hundred_and_says_truncated() {
    let home = Home::new();
    let (_ts, mut c) = server(&home, None).await;
    let r = browse(&mut c, "~/a", Some(2)).await;
    assert_eq!(names(&r), ["Alpha", "alink"]);
    assert!(r.truncated);
    let r = browse(&mut c, "~/a", Some(3)).await;
    assert!(!r.truncated);

    let dir = home.many("many", 230);
    let r = browse(&mut c, &dir, None).await;
    assert_eq!(r.entries.len(), 50);
    assert_eq!(r.entries[0].name, "d000");
    assert_eq!(r.entries[49].name, "d049");
    assert!(r.truncated);
    let r = browse(&mut c, &dir, Some(1000)).await;
    assert_eq!(r.entries.len(), 200);
    assert!(r.truncated);
    let r = browse(&mut c, &format!("{dir}d22"), Some(1000)).await;
    assert_eq!(
        names(&r),
        (220..230).map(|i| format!("d{i}")).collect::<Vec<_>>()
    );
    assert!(!r.truncated);
}

#[tokio::test]
async fn one_call_examines_a_bounded_number_of_entries() {
    let home = Home::new();
    let limits = Limits {
        browse_entries: 10,
        ..Limits::default()
    };
    let (_ts, mut c) = server(&home, Some(limits)).await;
    let dir = home.many("many", 30);
    let r = browse(&mut c, &dir, Some(200)).await;
    assert!(r.entries.len() <= 10, "{}", r.entries.len());
    assert!(r.truncated);
    // Under the cap the answer is whole.
    let r = browse(&mut c, "~/", None).await;
    assert_eq!(names(&r), ["Alpha", "alink", "alpine", "beta", "many"]);
    assert!(!r.truncated);
}

#[tokio::test]
async fn a_call_that_cannot_read_in_time_answers_with_nothing_and_truncated() {
    let home = Home::new();
    // No place to read in: every call runs out of time waiting.
    let limits = Limits {
        browse_concurrent: 0,
        browse_timeout: Duration::from_millis(50),
        ..Limits::default()
    };
    let (_ts, mut c) = server(&home, Some(limits)).await;
    let started = std::time::Instant::now();
    let r = browse(&mut c, "~/", None).await;
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(r.directory, format!("{}/", home.s()));
    assert!(r.entries.is_empty());
    assert!(r.truncated);
}

#[test]
fn the_fixed_test_home_does_not_exist() {
    assert!(!Path::new(ac_server::testing::TEST_HOME).exists());
}
