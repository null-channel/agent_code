use std::cell::RefCell;

use super::*;

/// Records what it was asked to open.
#[derive(Default)]
struct Recorder(RefCell<Vec<String>>);

impl Opener for Recorder {
    fn open(&self, url: &str) -> Result<(), String> {
        self.0.borrow_mut().push(url.to_owned());
        Ok(())
    }
}

fn opened(r: &Recorder) -> Vec<String> {
    r.0.borrow().clone()
}

#[test]
fn http_https_and_mailto_whose_text_is_the_address_open_at_once() {
    for (url, text) in [
        (
            "https://example.com/docs?a=1#b",
            "https://example.com/docs?a=1#b",
        ),
        ("http://example.com/", "http://example.com"),
        ("https://example.com/", "  https://example.com/  "),
        ("http://www.example.com/", "www.example.com"),
        ("mailto:a@b.example", "a@b.example"),
        (
            "mailto:a@b.example?subject=hi&body=x",
            "mailto:a@b.example?subject=hi&body=x",
        ),
        ("https://127.0.0.1:8080/x", "https://127.0.0.1:8080/x"),
    ] {
        let r = Recorder::default();
        let out = open_link(&r, url, text, false).unwrap();
        assert!(matches!(out, Outcome::Opened { .. }), "{url}: {out:?}");
        assert_eq!(opened(&r).len(), 1, "{url}");
    }
}

#[test]
fn everything_else_is_refused_and_nothing_is_started() {
    let cases: &[(&str, LinkError)] = &[
        ("file:///etc/passwd", LinkError::Scheme("file".into())),
        (
            "javascript:alert(1)",
            LinkError::Scheme("javascript".into()),
        ),
        ("data:text/html,hi", LinkError::Scheme("data".into())),
        ("vscode://open?x", LinkError::Scheme("vscode".into())),
        ("smb://host/share", LinkError::Scheme("smb".into())),
        ("ftp://host/", LinkError::Scheme("ftp".into())),
        ("https://user:pw@example.com/", LinkError::Credentials),
        ("https://user@example.com/", LinkError::Credentials),
        ("https://example.com/\u{0}", LinkError::Control),
        ("https://example.com/\u{7f}", LinkError::Control),
        ("https://example.com/\u{85}", LinkError::Control),
        ("https://example.com/a\nb", LinkError::Control),
        ("https://example.com/a\tb", LinkError::Control),
        (" https://example.com/", LinkError::Control),
        ("https://example.com/a b", LinkError::Control),
        ("https://example.com/\u{202e}fdp.exe", LinkError::Invisible),
        ("https://exa\u{200b}mple.com/", LinkError::Invisible),
        (
            "mailto:a@b.example?attach=/etc/passwd",
            LinkError::MailtoKey("attach".into()),
        ),
        (
            "mailto:a@b.example?Attach=x",
            LinkError::MailtoKey("Attach".into()),
        ),
        ("mailto:", LinkError::NoHost),
    ];
    for (url, want) in cases {
        let r = Recorder::default();
        let got = open_link(&r, url, url, false).unwrap_err();
        assert_eq!(&got, want, "{url:?}");
        // Confirming does not get past a refusal either.
        assert!(open_link(&r, url, url, true).is_err(), "{url:?}");
        assert!(opened(&r).is_empty(), "{url:?}");
    }
    let long = format!("https://example.com/{}", "a".repeat(MAX_LINK));
    assert_eq!(check(&long, "").unwrap_err(), LinkError::TooLong);
    assert!(matches!(
        check("not a url", "").unwrap_err(),
        LinkError::Control
    ));
    assert!(matches!(
        check("https//x", "").unwrap_err(),
        LinkError::Unparsable(_)
    ));
}

#[test]
fn a_link_whose_text_is_another_address_is_shown_first() {
    let r = Recorder::default();
    let out = open_link(
        &r,
        "https://evil.example/login",
        "https://bank.example",
        false,
    )
    .unwrap();
    let Outcome::Confirm { checked } = out else {
        panic!("not asked: {out:?}");
    };
    assert_eq!(checked.url, "https://evil.example/login");
    assert_eq!(checked.reasons, vec![Reason::TextDiffers]);
    assert_eq!(checked.host.as_deref(), Some("evil.example"));
    assert!(opened(&r).is_empty());
    // Plain words as the text are not the address either.
    let out = open_link(&r, "https://example.com/", "the docs", false).unwrap();
    assert!(matches!(out, Outcome::Confirm { .. }));
    assert!(opened(&r).is_empty());
}

#[test]
fn a_non_ascii_host_is_shown_in_punycode_even_when_the_text_matches() {
    let r = Recorder::default();
    // Cyrillic "а" in place of Latin "a".
    let raw = "https://\u{0430}pple.example/";
    let out = open_link(&r, raw, raw, false).unwrap();
    let Outcome::Confirm { checked } = out else {
        panic!("not asked: {out:?}");
    };
    assert_eq!(checked.url, "https://xn--pple-43d.example/");
    assert_eq!(checked.host.as_deref(), Some("xn--pple-43d.example"));
    assert_eq!(checked.reasons, vec![Reason::NonAsciiHost]);
    // A punycode host typed as such is just as foreign.
    let out = open_link(&r, "https://xn--pple-43d.example/", "", false).unwrap();
    assert!(
        matches!(out, Outcome::Confirm { checked } if checked.reasons.contains(&Reason::NonAsciiHost))
    );
    assert!(opened(&r).is_empty());
}

#[test]
fn confirmed_opens_only_the_exact_address_that_was_shown() {
    let r = Recorder::default();
    // The page sent the original form; what was shown is the canonical one.
    let raw = "https://\u{0430}pple.example/";
    assert_eq!(
        open_link(&r, raw, "", true).unwrap_err(),
        LinkError::NotShown
    );
    assert_eq!(
        open_link(&r, "HTTPS://Example.com", "", true).unwrap_err(),
        LinkError::NotShown
    );
    assert!(opened(&r).is_empty());
    let out = open_link(&r, "https://xn--pple-43d.example/", "", true).unwrap();
    assert_eq!(
        out,
        Outcome::Opened {
            url: "https://xn--pple-43d.example/".into()
        }
    );
    assert_eq!(opened(&r), vec!["https://xn--pple-43d.example/"]);
}

#[test]
fn what_is_opened_is_the_canonical_form() {
    let r = Recorder::default();
    let out = open_link(
        &r,
        "https://EXAMPLE.com:443/a/../b",
        "https://example.com/b",
        false,
    )
    .unwrap();
    assert_eq!(
        out,
        Outcome::Opened {
            url: "https://example.com/b".into()
        }
    );
    assert_eq!(opened(&r), vec!["https://example.com/b"]);
}

#[test]
fn a_failing_opener_is_reported() {
    struct Broken;
    impl Opener for Broken {
        fn open(&self, _: &str) -> Result<(), String> {
            Err("xdg-open: not found".into())
        }
    }
    let err = open_link(
        &Broken,
        "https://example.com/",
        "https://example.com/",
        false,
    )
    .unwrap_err();
    assert_eq!(err, LinkError::Open("xdg-open: not found".into()));
}

#[test]
fn the_outcome_is_what_the_page_reads() {
    let out = Outcome::Confirm {
        checked: check("https://evil.example/", "x").unwrap(),
    };
    assert_eq!(
        serde_json::to_value(&out).unwrap(),
        serde_json::json!({
            "kind": "confirm",
            "url": "https://evil.example/",
            "host": "evil.example",
            "reasons": ["text_differs"],
        })
    );
    let out = Outcome::Opened {
        url: "https://a.example/".into(),
    };
    assert_eq!(
        serde_json::to_value(&out).unwrap(),
        serde_json::json!({ "kind": "opened", "url": "https://a.example/" })
    );
}

#[test]
fn a_mailto_cannot_hide_a_query_a_fragment_or_a_header() {
    for url in [
        // Decoded before splitting by some mail programs: `?attach=` appears.
        "mailto:a@b.example%3Fattach=/etc/passwd",
        "mailto:a@b.example%3fattach=/etc/passwd",
        "mailto:a@b.example%26attach=/etc/passwd",
        "mailto:a@b.example%23x",
        "mailto:a@b.example%0Abcc:evil@x.example",
        "mailto:a@b.example#attach=/etc/passwd",
        // A line break in a header field adds a header.
        "mailto:a@b.example?subject=hi%0D%0ABcc:%20evil@x.example",
        "mailto:a@b.example?cc=c@d.example%0Aattach:/etc/passwd",
    ] {
        let r = Recorder::default();
        assert_eq!(
            open_link(&r, url, url, false).unwrap_err(),
            LinkError::MailtoHidden,
            "{url}"
        );
        assert!(open_link(&r, url, url, true).is_err(), "{url}");
        assert!(opened(&r).is_empty(), "{url}");
    }
    // An encoded key is still a key, and a line break in the body is fine.
    assert_eq!(
        check("mailto:a@b.example?%61ttach=/etc/passwd", "").unwrap_err(),
        LinkError::MailtoKey("attach".into())
    );
    let r = Recorder::default();
    let url = "mailto:a@b.example?subject=hi&body=line%0Aline";
    assert!(matches!(
        open_link(&r, url, url, false).unwrap(),
        Outcome::Opened { .. }
    ));
}

#[test]
fn a_backslash_in_the_text_is_never_taken_as_naming_the_address() {
    // The parser reads `\` as `/`: the host is evil.example, the text reads
    // as if it were good.example.
    let r = Recorder::default();
    let out = open_link(
        &r,
        "https://evil.example/@good.example",
        "https://evil.example\\@good.example",
        false,
    )
    .unwrap();
    let Outcome::Confirm { checked } = out else {
        panic!("not asked: {out:?}");
    };
    assert_eq!(checked.url, "https://evil.example/@good.example");
    assert_eq!(checked.reasons, vec![Reason::TextDiffers]);
    assert!(opened(&r).is_empty());
}
