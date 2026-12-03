//! Opening a link from the page (a link in agent output) in the person's
//! default browser or mail program.
//!
//! Agent output is untrusted, so the address is checked here, not only in
//! the page:
//!
//! - only `http`, `https` and `mailto`; nothing else (`file:`, custom
//!   schemes, `javascript:`) is opened;
//! - no control characters, spaces, or invisible and direction-changing
//!   characters anywhere in it, and no user name or password in it;
//! - a `mailto:` may carry only `subject`, `body`, `cc`, `bcc` and `to`
//!   (some mail programs attach a local file for `attach=`), no fragment, no
//!   encoded `?`, `&`, `#` or control character in its addresses (some mail
//!   programs decode before splitting), and no line break outside `body`;
//! - visible text with a backslash never counts as naming the address (the
//!   parser reads it as `/`);
//! - the address is opened in its canonical form (the WHATWG URL
//!   serialisation: a non-ASCII host in punycode, other non-ASCII
//!   percent-encoded), and when that differs from the link's visible text,
//!   or the host is not plain ASCII, the page must first show the person
//!   that exact form ([`Checked::reasons`]) and ask again with
//!   `confirmed`: then only that exact form is accepted, so the address
//!   shown is the address opened.
//!
//! This module knows nothing about Tauri; `commands.rs` calls it with an
//! [`Opener`].

use std::process::{Command, Stdio};

use serde::Serialize;
use url::Url;

/// The longest address accepted, in bytes.
pub const MAX_LINK: usize = 8192;

/// Query keys a `mailto:` link may carry.
const MAILTO_KEYS: &[&str] = &["subject", "body", "cc", "bcc", "to"];

/// Why an address is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LinkError {
    #[error("the address is longer than {MAX_LINK} bytes")]
    TooLong,
    #[error("the address contains control characters or spaces")]
    Control,
    #[error("the address contains invisible or direction-changing characters")]
    Invisible,
    #[error("not an address: {0}")]
    Unparsable(String),
    #[error("only http, https and mailto addresses are opened, not {0}:")]
    Scheme(String),
    #[error("the address has no host")]
    NoHost,
    #[error("the address carries a user name or password")]
    Credentials,
    #[error("a mailto address may not carry {0:?}")]
    MailtoKey(String),
    #[error("the mailto address hides a query, a fragment or control characters")]
    MailtoHidden,
    #[error("the address to open is not the one that was shown")]
    NotShown,
    #[error("could not start the program that opens links: {0}")]
    Open(String),
}

/// Why the person must see the address before it is opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// The link's visible text is not this address.
    TextDiffers,
    /// The host is not plain ASCII (shown in punycode): it may imitate
    /// another.
    NonAsciiHost,
}

/// An address that may be opened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Checked {
    /// The canonical form: what is shown and what is opened.
    pub url: String,
    /// The host as opened (punycode for a non-ASCII one); none for mailto.
    pub host: Option<String>,
    /// Empty when it may be opened at once.
    pub reasons: Vec<Reason>,
}

/// Characters that change how text reads without being seen: zero-width
/// characters, direction marks and overrides, the byte-order mark.
fn invisible(c: char) -> bool {
    matches!(c,
        '\u{00AD}'
        | '\u{061C}'
        | '\u{180E}'
        | '\u{200B}'..='\u{200F}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{2069}'
        | '\u{FEFF}')
}

/// The bytes `%XX` escapes in `s` stand for.
fn encoded_bytes(s: &str) -> impl Iterator<Item = u8> + '_ {
    s.as_bytes().windows(3).filter_map(|w| {
        if w[0] != b'%' {
            return None;
        }
        let hex = std::str::from_utf8(&w[1..]).ok()?;
        u8::from_str_radix(hex, 16).ok()
    })
}

/// The canonical form of `raw`, or why it is refused.
fn parse(raw: &str) -> Result<Url, LinkError> {
    if raw.len() > MAX_LINK {
        return Err(LinkError::TooLong);
    }
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(LinkError::Control);
    }
    if raw.chars().any(invisible) {
        return Err(LinkError::Invisible);
    }
    let url = Url::parse(raw).map_err(|e| LinkError::Unparsable(e.to_string()))?;
    match url.scheme() {
        "http" | "https" => {
            if url.host_str().is_none_or(str::is_empty) {
                return Err(LinkError::NoHost);
            }
            if !url.username().is_empty() || url.password().is_some() {
                return Err(LinkError::Credentials);
            }
        }
        "mailto" => {
            if url.path().is_empty() && url.query().is_none() {
                return Err(LinkError::NoHost);
            }
            // Some mail programs decode the whole address before splitting
            // it: an encoded `?`, `&` or `#` in the addresses could start a
            // query (`attach=`) the check above never saw.
            if url.fragment().is_some()
                || encoded_bytes(url.path()).any(|b| b"?&#".contains(&b) || b.is_ascii_control())
            {
                return Err(LinkError::MailtoHidden);
            }
            for (key, value) in url.query_pairs() {
                let lower = key.to_ascii_lowercase();
                if !MAILTO_KEYS.contains(&lower.as_str()) {
                    return Err(LinkError::MailtoKey(key.into_owned()));
                }
                // A line break outside the body could add a header.
                if lower != "body" && value.chars().any(char::is_control) {
                    return Err(LinkError::MailtoHidden);
                }
            }
        }
        other => return Err(LinkError::Scheme(other.to_owned())),
    }
    Ok(url)
}

/// Whether the host (or a mailto's addresses) is not plain ASCII.
fn non_ascii_host(url: &Url, raw: &str) -> bool {
    match url.host_str() {
        Some(host) => host.split('.').any(|label| {
            label
                .get(..4)
                .is_some_and(|p| p.eq_ignore_ascii_case("xn--"))
        }),
        // mailto: the addresses are in the path, percent-encoded when not ASCII.
        None => !raw.is_ascii() || url.path().contains('%'),
    }
}

/// Whether `text` (the link's visible text) names exactly `url`: the address
/// itself, an e-mail address for a mailto link, or `www.…` for `http://www.…`.
fn text_names(text: &str, url: &Url) -> bool {
    let text = text.trim();
    // A backslash reads as anything but the slash the parser makes of it
    // (`https://evil.example\@good.example` is evil.example).
    if text.is_empty() || text.contains('\\') {
        return false;
    }
    let mut forms = vec![text.to_owned()];
    if url.scheme() == "mailto" {
        forms.push(format!("mailto:{text}"));
    }
    if text
        .get(..4)
        .is_some_and(|p| p.eq_ignore_ascii_case("www."))
    {
        forms.push(format!("http://{text}"));
    }
    forms
        .iter()
        .filter_map(|f| parse(f).ok())
        .any(|f| f.as_str() == url.as_str())
}

/// Checks a link the person clicked: `raw` is its address, `text` what it
/// showed.
pub fn check(raw: &str, text: &str) -> Result<Checked, LinkError> {
    let url = parse(raw)?;
    let mut reasons = Vec::new();
    if !text_names(text, &url) {
        reasons.push(Reason::TextDiffers);
    }
    if non_ascii_host(&url, raw) {
        reasons.push(Reason::NonAsciiHost);
    }
    Ok(Checked {
        url: url.as_str().to_owned(),
        host: url.host_str().map(str::to_owned),
        reasons,
    })
}

/// What [`open_link`] did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Outcome {
    /// Handed to the person's browser or mail program.
    Opened { url: String },
    /// Not opened: show `checked.url` to the person, and ask again with
    /// `confirmed` and exactly that address.
    Confirm {
        #[serde(flatten)]
        checked: Checked,
    },
}

/// Starts the person's browser or mail program on an address.
pub trait Opener {
    fn open(&self, url: &str) -> Result<(), String>;
}

/// The desktop's own way: `xdg-open` (Linux and other Unix desktops) or
/// `open` (macOS), not waited for.
pub struct SystemOpener;

impl Opener for SystemOpener {
    fn open(&self, url: &str) -> Result<(), String> {
        let program = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let mut child = Command::new(program)
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{program}: {e}"))?;
        // Reaped on a thread of its own: some openers stay until the browser
        // has taken the address.
        std::thread::spawn(move || child.wait());
        Ok(())
    }
}

/// Opens `raw` when it may be opened at once, or when `confirmed` and `raw`
/// is exactly the canonical address the person was shown; otherwise says
/// what to show.
pub fn open_link(
    opener: &dyn Opener,
    raw: &str,
    text: &str,
    confirmed: bool,
) -> Result<Outcome, LinkError> {
    let checked = check(raw, text)?;
    if confirmed {
        if checked.url != raw {
            return Err(LinkError::NotShown);
        }
    } else if !checked.reasons.is_empty() {
        return Ok(Outcome::Confirm { checked });
    }
    opener.open(&checked.url).map_err(LinkError::Open)?;
    Ok(Outcome::Opened { url: checked.url })
}

#[cfg(test)]
mod tests;
