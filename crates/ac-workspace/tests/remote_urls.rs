//! A remote's URL and key, and credentials kept out of everything shown.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use ac_workspace::remote_url::{
    github_repo, is_directory_url, project_remote, repository_name, scrub, secrets_of,
};

#[test]
fn urls_and_keys() {
    // (origin as configured, url shown, key)
    let table: &[(&str, &str, &str)] = &[
        // The three forms of one repository.
        (
            "git@github.com:me/app.git",
            "git@github.com:me/app.git",
            "github.com/me/app",
        ),
        (
            "ssh://git@github.com/me/app",
            "ssh://git@github.com/me/app",
            "github.com/me/app",
        ),
        (
            "https://github.com/me/app.git",
            "https://github.com/me/app.git",
            "github.com/me/app",
        ),
        // http(s): user and password dropped.
        (
            "https://me:s3cret@github.com/me/app.git",
            "https://github.com/me/app.git",
            "github.com/me/app",
        ),
        (
            "https://ghp_token123@github.com/me/app",
            "https://github.com/me/app",
            "github.com/me/app",
        ),
        (
            "http://user:p%40ss@example.com/x/y/",
            "http://example.com/x/y/",
            "example.com/x/y",
        ),
        // Other forms: password dropped, user kept.
        (
            "ssh://git:hunter2@gitlab.example.com/group/sub/proj.git",
            "ssh://git@gitlab.example.com/group/sub/proj.git",
            "gitlab.example.com/group/sub/proj",
        ),
        (
            "deploy:hunter2@host.example:repos/app.git",
            "deploy@host.example:repos/app.git",
            "host.example/repos/app",
        ),
        // Host case lowered, path case kept.
        (
            "https://GitHub.COM/Me/App.git",
            "https://GitHub.COM/Me/App.git",
            "github.com/Me/App",
        ),
        (
            "HTTPS://github.com/me/app",
            "https://github.com/me/app",
            "github.com/me/app",
        ),
        // Default ports dropped from the key, others kept.
        (
            "https://github.com:443/me/app",
            "https://github.com:443/me/app",
            "github.com/me/app",
        ),
        (
            "ssh://git@host:22/me/app",
            "ssh://git@host:22/me/app",
            "host/me/app",
        ),
        (
            "ssh://git@host:2222/me/app.git",
            "ssh://git@host:2222/me/app.git",
            "host:2222/me/app",
        ),
        (
            "http://host:8080/me/app",
            "http://host:8080/me/app",
            "host:8080/me/app",
        ),
        (
            "git://host:9418/me/app",
            "git://host:9418/me/app",
            "host/me/app",
        ),
        (
            "ssh://git@[::1]:2222/me/app",
            "ssh://git@[::1]:2222/me/app",
            "[::1]:2222/me/app",
        ),
        // The scp form with no user, and with an absolute path.
        ("host:app.git", "host:app.git", "host/app"),
        (
            "git@host:/srv/git/app.git/",
            "git@host:/srv/git/app.git/",
            "host/srv/git/app",
        ),
        // A remote helper prefix stays in the URL.
        (
            "persistent-https::https://u:p@host/app",
            "persistent-https::https://host/app",
            "host/app",
        ),
        // Directories.
        ("/srv/repos/app.git", "/srv/repos/app.git", "/srv/repos/app"),
        ("/srv/repos/app/", "/srv/repos/app/", "/srv/repos/app"),
        (
            "/srv/repos/app/.git",
            "/srv/repos/app/.git",
            "/srv/repos/app",
        ),
        (
            "file:///srv/repos/app.git",
            "file:///srv/repos/app.git",
            "/srv/repos/app",
        ),
        ("../shared/app.git", "../shared/app.git", "/work/shared/app"),
        ("./sub", "./sub", "/work/top/sub"),
    ];
    let base = Path::new("/work/top");
    for (raw, url, key) in table {
        let r = project_remote(raw, Some(base)).unwrap_or_else(|| panic!("{raw}: no remote"));
        assert_eq!(&r.url, url, "url of {raw}");
        assert_eq!(&r.key, key, "key of {raw}");
    }
}

#[test]
fn nothing_for_empty_or_unresolvable() {
    assert!(project_remote("", None).is_none());
    assert!(project_remote("   ", None).is_none());
    // A relative directory with nothing to resolve it against.
    assert!(project_remote("../x", None).is_none());
}

#[test]
fn names_from_urls() {
    let table = [
        ("git@github.com:me/app.git", Some("app")),
        ("https://github.com/me/app", Some("app")),
        ("https://github.com/me/app.git/", Some("app")),
        ("host:app.git", Some("app")),
        ("/srv/repos/thing.git", Some("thing")),
        ("file:///srv/repos/thing", Some("thing")),
        ("https://host/", None),
    ];
    for (raw, name) in table {
        assert_eq!(repository_name(raw).as_deref(), name, "{raw}");
    }
}

#[test]
fn directories_and_github() {
    assert!(is_directory_url("/srv/x"));
    assert!(is_directory_url("file:///srv/x"));
    assert!(!is_directory_url("git@github.com:me/app"));
    let gh = project_remote("git@github.com:me/app.git", None).unwrap();
    assert_eq!(github_repo(&gh).as_deref(), Some("me/app"));
    let other = project_remote("git@gitlab.com:me/app.git", None).unwrap();
    assert_eq!(github_repo(&other), None);
    let deep = project_remote("https://github.com/a/b/c", None).unwrap();
    assert_eq!(github_repo(&deep), None);
}

#[test]
fn credentials_are_scrubbed_from_text() {
    let url = "https://alice:p%40ssw0rd@example.com/r.git";
    let secrets = secrets_of(url);
    assert!(secrets.contains(&"p%40ssw0rd".to_owned()));
    assert!(secrets.contains(&"p@ssw0rd".to_owned()));
    assert!(secrets.contains(&"alice".to_owned()));
    let text = "fatal: unable to access 'https://alice:p%40ssw0rd@example.com/r.git/': \
                could not resolve host (alice used p@ssw0rd)";
    let out = scrub(text, &secrets);
    for s in ["p%40ssw0rd", "p@ssw0rd", "alice"] {
        assert!(!out.contains(s), "{s} in {out}");
    }
    assert!(out.contains("https://***@example.com/r.git"), "{out}");
    // Any URL in the text, not only the one given.
    let out = scrub("see ssh://git:hunter2@host/x and https://tok@h/y", &[]);
    assert_eq!(out, "see ssh://git:***@host/x and https://***@h/y");
    // The scp form's password.
    let s = secrets_of("me:hunter2@host:x.git");
    assert_eq!(s, vec!["hunter2".to_owned()]);
    // An ssh user alone is not a secret.
    assert!(secrets_of("ssh://git@host/x").is_empty());
}
