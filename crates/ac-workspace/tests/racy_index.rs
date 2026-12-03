//! The racy-index problem: git's index trusts a file's timestamps and size,
//! so an edit that keeps the size and lands in the same second as the
//! moment the index recorded the file looks unchanged to anything that
//! trusts the index's stat data. Checkpoints, `now` diffs, revert and
//! `matches_checkpoint` must see such an edit however fast it was.
//!
//! The race is set up deterministically: the file is staged and rewritten
//! inside one second (retrying when a second boundary falls in between, which
//! is checked against the file's own timestamps), and the comparison runs only
//! after that second has passed, which is when trusting the index would go
//! wrong.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::os::unix::fs::MetadataExt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ac_workspace::{Point, Side};
use common::{TestRepo, session, turn};
use pretty_assertions::assert_eq;

const FILE: &str = "race.txt";
const OLD: &str = "aaaa\n";
const NEW: &str = "bbbb\n";

fn subsec_now() -> Duration {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    Duration::from_nanos(u64::from(now.subsec_nanos()))
}

/// Sleeps until just after the next whole second.
fn sleep_to_next_second() {
    std::thread::sleep(Duration::from_secs(1) - subsec_now() + Duration::from_millis(20));
}

/// Stages `OLD` and rewrites the file with `NEW` (same size, same inode)
/// within one second, so that the index entry's stat data still matches the
/// file. Returns once that second is over.
fn stage_and_rewrite_within_one_second(r: &TestRepo) {
    for _ in 0..20 {
        // Start early in a second so the three steps fit in it.
        if subsec_now() > Duration::from_millis(100) {
            sleep_to_next_second();
        }
        r.write(FILE, OLD);
        let staged = std::fs::metadata(r.path(FILE)).unwrap();
        r.git(&["add", FILE]);
        let index = std::fs::metadata(r.root.join(".git/index")).unwrap();
        r.write(FILE, NEW);
        let edited = std::fs::metadata(r.path(FILE)).unwrap();
        let second = staged.mtime();
        let same_second = [
            staged.ctime(),
            index.mtime(),
            edited.mtime(),
            edited.ctime(),
        ]
        .iter()
        .all(|s| *s == second);
        if same_second && staged.ino() == edited.ino() && staged.len() == edited.len() {
            // Let that second pass: only then does the index look trustworthy.
            sleep_to_next_second();
            return;
        }
    }
    panic!("could not stage and rewrite a file within one second");
}

#[tokio::test]
async fn a_same_size_edit_in_the_same_second_is_never_missed() {
    let r = TestRepo::new();
    r.write(FILE, OLD);
    r.git(&["add", FILE]);
    r.git(&["commit", "-q", "-m", "race"]);
    let ws = r.ws().await;
    let (s, t) = (session(), turn());
    let before = ws.checkpoint(&s, &t, Side::Before).await.unwrap();

    stage_and_rewrite_within_one_second(&r);
    // The user's index still records the old content with matching stat
    // data: this is exactly the racily clean state.
    assert_eq!(r.git(&["show", &format!(":{FILE}")]), OLD);

    assert!(
        !ws.matches_checkpoint(&s, Point::Before(t.clone()))
            .await
            .unwrap(),
        "matches_checkpoint missed the edit"
    );
    let d = ws
        .diff(&s, Point::Before(t.clone()), Point::Now, None)
        .await
        .unwrap();
    let paths: Vec<_> = d.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, [FILE], "the diff against now missed the edit");
    let after = ws.checkpoint(&s, &t, Side::After).await.unwrap();
    assert_ne!(after.id, before.id);
    assert_eq!(r.git(&["show", &format!("{}:{FILE}", after.id)]), NEW);

    // Revert sees the difference too, and puts the old content back.
    let out = ws.revert(&s, Point::Before(t.clone()), None).await.unwrap();
    assert_eq!(out.files, [FILE]);
    assert_eq!(r.read(FILE), OLD.as_bytes());
    assert!(ws.matches_checkpoint(&s, Point::Before(t)).await.unwrap());
}
