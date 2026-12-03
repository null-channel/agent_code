#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use ac_protocol::ErrorCode;
use ac_protocol::methods::{
    DiffPoint, FsEncoding, FsEntryKind, FsReadParams, FsRoot, FsSearchKind,
};
use ac_protocol::model::LineRange;
use ac_workspace::{FsLimits, Point, Side, Workspace, WorkspaceError};
use base64::Engine as _;
use common::{TestRepo, session, symlink, turn};
use pretty_assertions::assert_eq;

fn populate(r: &TestRepo) {
    r.write(".gitignore", "target/\n*.log\n");
    r.write("src/main.rs", "fn main() {\n    println!(\"Hello\");\n}\n");
    r.write("src/lib.rs", "pub fn hello() {}\n// hello again\n");
    r.write("docs/naïve notes.md", "Ünïcode line\nhello world\n");
    r.write("target/build.rs", "hello from an ignored file\n");
    r.write("app.log", "hello log\n");
    r.write(".hidden.txt", "hello hidden\n");
    r.write("blob.bin", [b'h', b'e', 0, 1, 2]);
}

fn names(ws_list: &ac_protocol::methods::FsListResult) -> Vec<String> {
    ws_list
        .entries
        .iter()
        .map(|e| format!("{} {}", e.kind, e.path))
        .collect()
}

fn field_of(e: &WorkspaceError) -> (ErrorCode, Option<String>) {
    let o = e.to_error_object();
    (o.code, o.data.and_then(|d| d.field))
}

#[tokio::test]
async fn list_respects_ignores_and_orders_directories_first() {
    let r = TestRepo::new();
    populate(&r);
    symlink("src", &r.path("srclink"));
    let ws = r.ws().await;
    let root = ws.fs_list("").await.unwrap();
    assert_eq!(
        names(&root),
        vec![
            "dir docs",
            "dir src",
            "file .gitignore",
            "file .hidden.txt",
            "file README.md",
            "file blob.bin",
            "symlink srclink",
        ]
    );
    let readme = root.entries.iter().find(|e| e.name == "README.md").unwrap();
    assert_eq!(readme.size, Some(6));
    let docs = ws.fs_list("docs").await.unwrap();
    assert_eq!(names(&docs), vec!["file docs/naïve notes.md"]);
    // Listing through a symlink that stays inside the root is allowed.
    let via = ws.fs_list("srclink").await.unwrap();
    assert_eq!(
        names(&via),
        vec!["file srclink/lib.rs", "file srclink/main.rs"]
    );
    assert_eq!(via.entries[0].kind, FsEntryKind::File);
    let e = ws.fs_list("src/main.rs").await.unwrap_err();
    assert_eq!(
        field_of(&e),
        (ErrorCode::INVALID_PARAMS, Some("path".into()))
    );
}

#[tokio::test]
async fn read_ranges_caps_and_encodings() {
    let r = TestRepo::new();
    populate(&r);
    let ws = r.ws().await;
    let f = ws.fs_read("docs/naïve notes.md", None).await.unwrap();
    assert_eq!(f.content, "Ünïcode line\nhello world\n");
    assert_eq!((f.encoding, f.truncated), (FsEncoding::Utf8, false));
    assert_eq!(f.path, "docs/naïve notes.md");
    let range = LineRange {
        start_line: 2,
        end_line: 2,
    };
    let f = ws
        .fs_read("./src/../src/main.rs", Some(range))
        .await
        .unwrap();
    assert_eq!(f.content, "    println!(\"Hello\");\n");
    assert_eq!(f.path, "src/main.rs");
    let past_end = LineRange {
        start_line: 10,
        end_line: 20,
    };
    assert_eq!(
        ws.fs_read("src/main.rs", Some(past_end))
            .await
            .unwrap()
            .content,
        ""
    );
    let bad = LineRange {
        start_line: 0,
        end_line: 1,
    };
    let e = ws.fs_read("src/main.rs", Some(bad)).await.unwrap_err();
    assert_eq!(field_of(&e).1.as_deref(), Some("range"));

    let b = ws.fs_read("blob.bin", None).await.unwrap();
    assert_eq!(b.encoding, FsEncoding::Base64);
    assert_eq!(
        base64::engine::general_purpose::STANDARD
            .decode(&b.content)
            .unwrap(),
        vec![b'h', b'e', 0, 1, 2]
    );
    // Absolute paths inside the root are accepted.
    let abs = r.path("README.md").to_string_lossy().into_owned();
    assert_eq!(ws.fs_read(&abs, None).await.unwrap().content, "hello\n");
    let e = ws.fs_read("src", None).await.unwrap_err();
    assert_eq!(field_of(&e).1.as_deref(), Some("path"));
    let e = ws.fs_read("missing.txt", None).await.unwrap_err();
    assert!(matches!(e, WorkspaceError::PathNotFound { .. }), "{e:?}");
}

#[tokio::test]
async fn large_files_are_cut_at_the_cap() {
    let r = TestRepo::new();
    let line = "0123456789abcdef\n";
    let big: String = line.repeat(200_000); // 3.4 MB
    r.write("big.txt", &big);
    let ws = r.ws().await;
    let f = ws.fs_read("big.txt", None).await.unwrap();
    assert!(f.truncated);
    assert_eq!(f.size, big.len() as u64);
    assert_eq!(f.content.len(), 1024 * 1024);

    let small = Workspace::open(
        &r.root,
        r.options_with(FsLimits {
            read_max_bytes: 10,
            global_gitignore: false,
            ..FsLimits::default()
        }),
    )
    .await
    .unwrap();
    let range = LineRange {
        start_line: 1000,
        end_line: 1001,
    };
    let f = small.fs_read("big.txt", Some(range)).await.unwrap();
    assert_eq!((f.content.as_str(), f.truncated), ("0123456789", true));
    // A cut inside a multi-byte character stays valid text.
    r.write("accents.txt", "ééééééé");
    let f = small.fs_read("accents.txt", None).await.unwrap();
    assert_eq!(
        (f.content.as_str(), f.encoding),
        ("ééééé", FsEncoding::Utf8)
    );

    // The same caps apply when reading at a checkpoint.
    let s = session();
    let t = turn();
    small.checkpoint(&s, &t, Side::After).await.unwrap();
    let f = small
        .read_at(&s, Point::After(t), "big.txt", None)
        .await
        .unwrap();
    assert_eq!((f.content.as_str(), f.truncated), ("0123456789", true));
    assert_eq!(f.size, big.len() as u64);
}

#[tokio::test]
async fn escapes_are_refused_with_the_field_named() {
    let r = TestRepo::new();
    populate(&r);
    let outside = r.home.join("secret.txt");
    std::fs::write(&outside, "secret\n").unwrap();
    symlink(outside.to_str().unwrap(), &r.path("leak.txt"));
    symlink(r.home.to_str().unwrap(), &r.path("leakdir"));
    symlink("../../home", &r.path("src/relleak"));
    let ws = r.ws().await;
    for bad in [
        "../home/secret.txt",
        "src/../../home/secret.txt",
        "/etc/passwd",
        "leak.txt",
        "leakdir/secret.txt",
        "src/relleak/secret.txt",
        "leakdir/does-not-exist.txt",
    ] {
        let e = ws.fs_read(bad, None).await.unwrap_err();
        assert!(
            matches!(e, WorkspaceError::PathEscapes { .. }),
            "{bad}: {e:?}"
        );
        assert_eq!(
            field_of(&e),
            (ErrorCode::INVALID_PARAMS, Some("path".into())),
            "{bad}"
        );
    }
    for bad in ["..", "leakdir", "src/relleak"] {
        let e = ws.fs_list(bad).await.unwrap_err();
        assert!(
            matches!(e, WorkspaceError::PathEscapes { .. }),
            "{bad}: {e:?}"
        );
    }
    // Listing shows the escaping links but search never follows them.
    let hits = ws
        .fs_search("secret", FsSearchKind::Content, None)
        .await
        .unwrap();
    assert!(hits.matches.is_empty(), "{hits:?}");
    let s = session();
    ws.checkpoint(&s, &turn(), Side::Before).await.unwrap();
    let e = ws
        .read_at(&s, Point::Start, "../home/secret.txt", None)
        .await
        .unwrap_err();
    assert_eq!(field_of(&e).1.as_deref(), Some("path"));
}

#[tokio::test]
async fn search_by_name_and_content() {
    let r = TestRepo::new();
    populate(&r);
    let ws = r.ws().await;
    let files = ws
        .fs_search("main", FsSearchKind::Files, None)
        .await
        .unwrap();
    assert_eq!(files.matches[0].path, "src/main.rs");
    assert!(files.matches.iter().all(|m| m.line.is_none()));
    let files = ws.fs_search("nn", FsSearchKind::Files, None).await.unwrap();
    let paths: Vec<_> = files.matches.iter().map(|m| m.path.as_str()).collect();
    assert_eq!(paths, vec!["docs/naïve notes.md"]);
    let ignored = ws
        .fs_search("build", FsSearchKind::Files, None)
        .await
        .unwrap();
    assert!(ignored.matches.is_empty(), "{ignored:?}");

    // Smart case: lower case matches any case, upper case only itself.
    let any = ws
        .fs_search("hello", FsSearchKind::Content, None)
        .await
        .unwrap();
    let got: Vec<_> = any
        .matches
        .iter()
        .map(|m| format!("{}:{}", m.path, m.line.unwrap()))
        .collect();
    assert_eq!(
        got,
        vec![
            ".hidden.txt:1",
            "README.md:1",
            "docs/naïve notes.md:2",
            "src/lib.rs:1",
            "src/lib.rs:2",
            "src/main.rs:2",
        ]
    );
    let exact = ws
        .fs_search("Hello", FsSearchKind::Content, None)
        .await
        .unwrap();
    assert_eq!(exact.matches.len(), 1);
    assert_eq!(
        exact.matches[0].text.as_deref(),
        Some("    println!(\"Hello\");")
    );
    let uni = ws
        .fs_search("ünï", FsSearchKind::Content, None)
        .await
        .unwrap();
    assert_eq!(uni.matches.len(), 1, "smart case folds non-ASCII too");
    // Literal, not a pattern.
    let lit = ws
        .fs_search("fn.*", FsSearchKind::Content, None)
        .await
        .unwrap();
    assert!(lit.matches.is_empty());

    let capped = ws
        .fs_search("hello", FsSearchKind::Content, Some(2))
        .await
        .unwrap();
    assert_eq!((capped.matches.len(), capped.truncated), (2, true));
    let capped = ws
        .fs_search("s", FsSearchKind::Files, Some(1))
        .await
        .unwrap();
    assert_eq!((capped.matches.len(), capped.truncated), (1, true));
    let e = ws
        .fs_search("", FsSearchKind::Content, None)
        .await
        .unwrap_err();
    assert_eq!(field_of(&e).1.as_deref(), Some("query"));
    let e = ws
        .fs_search("x", FsSearchKind::Unknown("regex".into()), None)
        .await
        .unwrap_err();
    assert_eq!(field_of(&e).1.as_deref(), Some("kind"));
}

#[tokio::test]
async fn read_at_a_checkpoint() {
    let r = TestRepo::new();
    populate(&r);
    let ws = r.ws().await;
    let s = session();
    let t = turn();
    ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    r.write("src/main.rs", "changed\n");
    r.remove("docs/naïve notes.md");
    symlink("src/lib.rs", &r.path("link"));
    ws.checkpoint(&s, &t, Side::After).await.unwrap();
    r.write("src/main.rs", "changed again\n");

    let params = |at: Option<DiffPoint>, path: &str| FsReadParams {
        root: FsRoot {
            session_id: Some(s.clone()),
            project_id: None,
        },
        path: path.to_owned(),
        range: None,
        at,
    };
    let read = |p: FsReadParams| {
        let ws = ws.clone();
        let s = s.clone();
        async move { ws.fs_read_params(Some(&s), &p).await }
    };
    let start = read(params(Some(DiffPoint::Start), "src/main.rs"))
        .await
        .unwrap();
    assert!(start.content.starts_with("fn main()"));
    let after = read(params(Some(DiffPoint::Turn(t.clone())), "src/main.rs"))
        .await
        .unwrap();
    assert_eq!(after.content, "changed\n");
    let now = read(params(Some(DiffPoint::Now), "src/main.rs"))
        .await
        .unwrap();
    assert_eq!(now.content, "changed again\n");
    let now = read(params(None, "src/main.rs")).await.unwrap();
    assert_eq!(now.content, "changed again\n");
    let old = read(params(Some(DiffPoint::Start), "docs/naïve notes.md"))
        .await
        .unwrap();
    assert_eq!(old.content, "Ünïcode line\nhello world\n");
    let link = read(params(Some(DiffPoint::Turn(t.clone())), "link"))
        .await
        .unwrap();
    assert_eq!(link.content, "src/lib.rs");
    let bin = read(params(Some(DiffPoint::Start), "blob.bin"))
        .await
        .unwrap();
    assert_eq!(bin.encoding, FsEncoding::Base64);

    let e = read(params(
        Some(DiffPoint::Turn(t.clone())),
        "docs/naïve notes.md",
    ))
    .await
    .unwrap_err();
    assert!(matches!(e, WorkspaceError::PathNotFound { .. }), "{e:?}");
    let e = read(params(Some(DiffPoint::Start), "src"))
        .await
        .unwrap_err();
    assert!(matches!(e, WorkspaceError::WrongKind { .. }), "{e:?}");
    // A project root (no session) cannot read at a checkpoint.
    let e = ws
        .fs_read_params(None, &params(Some(DiffPoint::Start), "src/main.rs"))
        .await
        .unwrap_err();
    assert_eq!(e.to_error_object().code, ErrorCode::UNSUPPORTED);
}

/// A submodule entry in a checkpoint reads as "not a file", not as an
/// internal error.
#[tokio::test]
async fn read_at_a_checkpoint_refuses_a_submodule() {
    let r = TestRepo::new();
    std::fs::create_dir(r.path("nested")).unwrap();
    r.write("nested/x", "x\n");
    r.git_in(&r.path("nested"), &["init", "-q"]);
    r.git_in(&r.path("nested"), &["add", "x"]);
    r.git_in(&r.path("nested"), &["commit", "-q", "-m", "x"]);
    let ws = r.ws().await;
    let (s, t) = (session(), turn());
    ws.checkpoint(&s, &t, Side::Before).await.unwrap();
    let e = ws
        .read_at(&s, Point::Start, "nested", None)
        .await
        .unwrap_err();
    assert!(matches!(e, WorkspaceError::WrongKind { .. }), "{e:?}");
    assert_eq!(
        field_of(&e),
        (ErrorCode::INVALID_PARAMS, Some("path".into()))
    );
}
