//! Repository content that git would otherwise fetch or convert: a
//! promisor remote for a missing object, and filter drivers whose output is
//! in the user's index.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_workspace::{Point, Side};
use common::{TestRepo, plain_git, script, session, turn};
use pretty_assertions::assert_eq;

/// A partial clone fetches missing objects from its promisor remote when a
/// command needs one; here the remote's URL runs the marker. Reading a
/// checkpoint whose blob is gone fails instead.
#[tokio::test]
async fn a_missing_object_is_never_fetched() {
    let r = TestRepo::new();
    let marker = r.home.join("marker");
    let mark = r.home.join("bin/mark");
    script(&mark, &format!("echo \"$1\" >> '{}'", marker.display()));
    r.write("gone.txt", "an object that will be missing\n");
    let ws = r.ws().await;
    let (s, t) = (session(), turn());
    let cp = ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    let blob = r.git(&["rev-parse", &format!("{}:gone.txt", cp.id)]);
    let blob = blob.trim();
    std::fs::remove_file(
        r.root
            .join(format!(".git/objects/{}/{}", &blob[..2], &blob[2..])),
    )
    .unwrap();
    for (k, v) in [
        ("core.repositoryformatversion", "1".to_owned()),
        ("extensions.partialClone", "planted".to_owned()),
        ("remote.planted.promisor", "true".to_owned()),
        ("remote.planted.url", format!("ext::{} ext", mark.display())),
        ("protocol.ext.allow", "always".to_owned()),
    ] {
        r.git(&["config", k, &v]);
    }
    let ws = r.ws().await;
    ws.read_at(&s, Point::Before(t.clone()), "gone.txt", None)
        .await
        .unwrap_err();
    // A diff needs the old content too.
    r.write("gone.txt", "changed\n");
    ws.diff(&s, Point::Before(t.clone()), Point::Now, None)
        .await
        .unwrap_err();
    assert_eq!(std::fs::read_to_string(&marker).unwrap_or_default(), "");

    // Control: plain git tries the fetch, which runs the marker.
    plain_git(&r, &r.root, &["cat-file", "-p", blob]);
    assert_eq!(
        std::fs::read_to_string(&marker).unwrap_or_default(),
        "ext\n"
    );
}

/// A repository using a filter (as Git LFS does) has the filtered form in
/// its index. A checkpoint holds the file as it is on disk all the same,
/// also when the index's stat data says the file is unchanged.
#[tokio::test]
async fn filtered_files_are_checkpointed_as_they_are_on_disk() {
    let r = TestRepo::new();
    r.git(&["config", "filter.upper.clean", "tr a-z A-Z"]);
    r.git(&["config", "filter.upper.smudge", "cat"]);
    r.write(".gitattributes", "*.up filter=upper\n");
    r.write("f.up", "lower case on disk\n");
    // Old enough that the index's stat data is trusted.
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(r.path("f.up"))
        .unwrap()
        .set_modified(old)
        .unwrap();
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "filtered"]);
    assert_eq!(r.git(&["show", "HEAD:f.up"]), "LOWER CASE ON DISK\n");

    let ws = r.ws().await;
    let (s, t) = (session(), turn());
    ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    let read = ws
        .read_at(&s, Point::Before(t.clone()), "f.up", None)
        .await
        .unwrap();
    assert_eq!(read.content, "lower case on disk\n");
    // Reverting writes those bytes back, with no smudge filter.
    r.write("f.up", "edited\n");
    ws.revert_to_turn(&s, &t, None).await.unwrap();
    assert_eq!(r.read("f.up"), b"lower case on disk\n");
}

/// Driver names are bytes: one that is not UTF-8, or that holds
/// characters `-c` would misread, is overridden all the same.
#[tokio::test]
async fn odd_filter_driver_names_are_overridden() {
    use std::io::Write;
    let r = TestRepo::new();
    let marker = r.home.join("marker");
    let mark = r.home.join("bin/mark-cat");
    script(
        &mark,
        &format!("echo \"$1\" >> '{}'\nexec cat", marker.display()),
    );
    let names: [&[u8]; 5] = [b"\xff\xfe", b"caf\xc3\xa9", b"x y", b"a=b", b"Q\\\"q"];
    let mut attrs = Vec::new();
    {
        let mut cfg = std::fs::File::options()
            .append(true)
            .open(r.root.join(".git/config"))
            .unwrap();
        for (i, n) in names.iter().enumerate() {
            cfg.write_all(b"[filter \"").unwrap();
            // A quote or backslash in a subsection is written escaped.
            for b in *n {
                if *b == b'"' || *b == b'\\' {
                    cfg.write_all(b"\\").unwrap();
                }
                cfg.write_all(&[*b]).unwrap();
            }
            writeln!(
                cfg,
                "\"]\n\tclean = {m} clean{i}\n\tsmudge = {m} smudge{i}\n\tprocess = {m} process{i}",
                m = mark.display()
            )
            .unwrap();
            let attr_name: Vec<u8> = n
                .iter()
                .map(|b| if *b == b' ' { b'_' } else { *b })
                .collect();
            if attr_name.as_slice() != *n {
                continue;
            }
            attrs.extend_from_slice(format!("f{i} filter=").as_bytes());
            attrs.extend_from_slice(n);
            attrs.push(b'\n');
            r.write(&format!("f{i}"), format!("file {i}\n"));
        }
    }
    std::fs::write(r.root.join(".git/info/attributes"), &attrs).unwrap();
    let ws = r.ws().await;
    let (s, t) = (session(), turn());
    ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    for i in 0..names.len() {
        if r.exists(&format!("f{i}")) {
            r.write(&format!("f{i}"), format!("edited {i}\n"));
        }
    }
    ws.checkpoint(&s, &t, Side::After).await.unwrap();
    ws.diff(&s, Point::Start, Point::Now, None).await.unwrap();
    ws.revert_to_turn(&s, &t, None).await.unwrap();
    assert_eq!(std::fs::read_to_string(&marker).unwrap_or_default(), "");
    // Control: plain git runs them.
    r.write("f0", "control\n");
    plain_git(&r, &r.root, &["add", "-A"]);
    assert!(
        std::fs::read_to_string(&marker)
            .unwrap_or_default()
            .contains("process0"),
        "control"
    );
}
