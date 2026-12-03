//! `fs/read`: a file's content with a line range, a size cap and base64 for
//! binary data. The same rendering serves reads of the working tree and of a
//! checkpoint.

use std::io::{BufRead, BufReader, Read};
use std::path::Path;

use ac_protocol::methods::{FsEncoding, FsReadResult};
use ac_protocol::model::LineRange;
use base64::Engine as _;

use crate::error::{Result, WorkspaceError};
use crate::fs::path::resolve_existing;

/// How many leading bytes are checked for a NUL when deciding "binary".
const SNIFF_BYTES: usize = 8000;

/// Checks a requested line range.
pub(crate) fn check_range(range: Option<&LineRange>) -> Result<()> {
    if let Some(r) = range
        && (r.start_line == 0 || r.end_line < r.start_line)
    {
        return Err(WorkspaceError::param(
            "range",
            "lines are 1-based and `end_line` must not be before `start_line`",
        ));
    }
    Ok(())
}

/// Reads at most `cap` bytes of content (all of it, or only `range`) from
/// `reader`. Returns the bytes and whether they were cut at `cap`.
pub(crate) fn read_capped(
    reader: impl Read,
    range: Option<&LineRange>,
    cap: u64,
) -> std::io::Result<(Vec<u8>, bool)> {
    let cap_usize = usize::try_from(cap).unwrap_or(usize::MAX);
    match range {
        None => {
            let mut buf = Vec::new();
            reader.take(cap.saturating_add(1)).read_to_end(&mut buf)?;
            let truncated = buf.len() > cap_usize;
            buf.truncate(cap_usize);
            Ok((buf, truncated))
        }
        Some(r) => {
            // Streams buffer by buffer rather than line by line, so a very
            // long line (before or inside the range) never sits in memory
            // whole: only up to `cap` bytes are ever kept.
            let mut reader = BufReader::new(reader);
            let mut out = Vec::new();
            let mut line_no: u32 = 1;
            let mut truncated = false;
            let mut done = false;
            while !done {
                let buf = reader.fill_buf()?;
                if buf.is_empty() {
                    break;
                }
                let mut consumed = 0;
                while consumed < buf.len() {
                    let rest = &buf[consumed..];
                    let newline = rest.iter().position(|b| *b == b'\n');
                    let seg = &rest[..newline.map_or(rest.len(), |i| i + 1)];
                    if line_no >= r.start_line {
                        let room = cap_usize - out.len();
                        if seg.len() > room {
                            out.extend_from_slice(&seg[..room]);
                            truncated = true;
                            done = true;
                            break;
                        }
                        out.extend_from_slice(seg);
                    }
                    consumed += seg.len();
                    if newline.is_some() {
                        if line_no >= r.end_line {
                            done = true;
                            break;
                        }
                        line_no = line_no.saturating_add(1);
                    }
                }
                reader.consume(consumed);
            }
            Ok((out, truncated))
        }
    }
}

/// Builds the response: UTF-8 when the bytes are text, base64 otherwise. A
/// cut in the middle of a UTF-8 character is trimmed back to the character
/// boundary so truncated text stays text.
pub(crate) fn render(path: String, mut bytes: Vec<u8>, size: u64, truncated: bool) -> FsReadResult {
    let sniff = &bytes[..bytes.len().min(SNIFF_BYTES)];
    let text = if sniff.contains(&0) {
        None
    } else {
        match std::str::from_utf8(&bytes) {
            Ok(_) => Some(()),
            Err(e) if truncated && e.error_len().is_none() => {
                bytes.truncate(e.valid_up_to());
                Some(())
            }
            Err(_) => None,
        }
    };
    let (content, encoding) = match text {
        Some(()) => (
            String::from_utf8_lossy(&bytes).into_owned(),
            FsEncoding::Utf8,
        ),
        None => (
            base64::engine::general_purpose::STANDARD.encode(&bytes),
            FsEncoding::Base64,
        ),
    };
    FsReadResult {
        path,
        content,
        encoding,
        size,
        truncated,
    }
}

/// Reads a working-tree file under `root`.
pub(crate) fn read_file(
    root: &Path,
    raw: &str,
    range: Option<&LineRange>,
    cap: u64,
) -> Result<FsReadResult> {
    check_range(range)?;
    let (rel, real) = resolve_existing(root, "path", raw)?;
    let meta =
        std::fs::metadata(&real).map_err(|e| WorkspaceError::io(format!("reading `{raw}`"), e))?;
    if !meta.is_file() {
        return Err(WorkspaceError::WrongKind {
            field: "path".to_owned(),
            path: raw.to_owned(),
            expected: "file",
        });
    }
    let file = std::fs::File::open(&real)
        .map_err(|e| WorkspaceError::io(format!("opening `{raw}`"), e))?;
    let (bytes, truncated) = read_capped(file, range, cap)
        .map_err(|e| WorkspaceError::io(format!("reading `{raw}`"), e))?;
    Ok(render(rel.as_string(), bytes, meta.len(), truncated))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_and_ranges() {
        let data = b"one\ntwo\nthree\nfour\n";
        let (b, t) = read_capped(&data[..], None, 5).unwrap();
        assert_eq!((b.as_slice(), t), (&b"one\nt"[..], true));
        let r = LineRange {
            start_line: 2,
            end_line: 3,
        };
        let (b, t) = read_capped(&data[..], Some(&r), 100).unwrap();
        assert_eq!((b.as_slice(), t), (&b"two\nthree\n"[..], false));
        let (b, t) = read_capped(&data[..], Some(&r), 6).unwrap();
        assert_eq!((b.as_slice(), t), (&b"two\nth"[..], true));
        let r = LineRange {
            start_line: 4,
            end_line: 9,
        };
        let (b, t) = read_capped(&data[..], Some(&r), 100).unwrap();
        assert_eq!((b.as_slice(), t), (&b"four\n"[..], false));
        // A range that ends exactly at the cap is not truncated.
        let r = LineRange {
            start_line: 1,
            end_line: 1,
        };
        let (b, t) = read_capped(&data[..], Some(&r), 4).unwrap();
        assert_eq!((b.as_slice(), t), (&b"one\n"[..], false));
    }

    /// A line far longer than the cap is never held whole: an endless line
    /// still returns at the cap, and one before the range is skipped
    /// without being buffered.
    #[test]
    fn long_lines_stay_within_the_cap() {
        let r = LineRange {
            start_line: 1,
            end_line: 1,
        };
        let (b, t) = read_capped(std::io::repeat(b'a'), Some(&r), 10).unwrap();
        assert_eq!((b.len(), t), (10, true));
        let long = std::io::repeat(b'a')
            .take(64 * 1024 * 1024)
            .chain(&b"\nsecond\n"[..]);
        let r = LineRange {
            start_line: 2,
            end_line: 2,
        };
        let (b, t) = read_capped(long, Some(&r), 100).unwrap();
        assert_eq!((b.as_slice(), t), (&b"second\n"[..], false));
    }

    #[test]
    fn renders_text_binary_and_cut_characters() {
        let r = render("a".into(), "héllo".as_bytes()[..2].to_vec(), 6, true);
        assert_eq!(r.encoding, FsEncoding::Utf8);
        assert_eq!(r.content, "h");
        let r = render("b".into(), vec![0, 1, 2], 3, false);
        assert_eq!(r.encoding, FsEncoding::Base64);
        assert_eq!(r.content, "AAEC");
        let r = render("c".into(), vec![0xff, 0xfe], 2, false);
        assert_eq!(r.encoding, FsEncoding::Base64);
    }
}
