//! A line reader with a length limit, so a driver cannot make the host
//! buffer an unbounded line.

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

/// Why a line could not be read.
#[derive(Debug, thiserror::Error)]
pub(crate) enum LineError {
    /// The line is longer than the limit. The rest of it is still unread.
    #[error("line longer than {max} bytes")]
    TooLong {
        /// The limit.
        max: usize,
    },
    /// Reading failed.
    #[error("read failed: {0}")]
    Io(#[from] std::io::Error),
}

/// Reads `\n`-terminated lines of at most `max` bytes (excluding the
/// terminator and an optional `\r` before it).
pub(crate) struct LineReader<R> {
    inner: BufReader<R>,
    max: usize,
}

impl<R: AsyncRead + Unpin> LineReader<R> {
    pub(crate) fn new(inner: R, max: usize) -> Self {
        Self {
            inner: BufReader::new(inner),
            max,
        }
    }

    /// Reads the next line into `buf` (cleared first), terminator included
    /// when present. `Ok(false)` at end of input with nothing read; a last
    /// line without a terminator is returned as a line.
    pub(crate) async fn next_line(&mut self, buf: &mut Vec<u8>) -> Result<bool, LineError> {
        buf.clear();
        // One byte of slack for a `\r` before the newline.
        let limit = self.max.saturating_add(1);
        loop {
            let available = self.inner.fill_buf().await?;
            if available.is_empty() {
                if buf.len() > self.max {
                    return Err(LineError::TooLong { max: self.max });
                }
                return Ok(!buf.is_empty());
            }
            match available.iter().position(|b| *b == b'\n') {
                Some(pos) => {
                    if buf.len() + pos > limit {
                        self.inner.consume(pos + 1);
                        return Err(LineError::TooLong { max: self.max });
                    }
                    buf.extend_from_slice(&available[..=pos]);
                    self.inner.consume(pos + 1);
                    let body = buf.len() - 1 - usize::from(buf.ends_with(b"\r\n"));
                    if body > self.max {
                        return Err(LineError::TooLong { max: self.max });
                    }
                    return Ok(true);
                }
                None => {
                    let n = available.len();
                    if buf.len() + n > limit {
                        self.inner.consume(n);
                        return Err(LineError::TooLong { max: self.max });
                    }
                    buf.extend_from_slice(available);
                    self.inner.consume(n);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn read_all(input: &[u8], max: usize) -> Vec<Result<String, String>> {
        let mut r = LineReader::new(input, max);
        let mut out = Vec::new();
        let mut buf = Vec::new();
        loop {
            match r.next_line(&mut buf).await {
                Ok(true) => out.push(Ok(String::from_utf8_lossy(&buf).into_owned())),
                Ok(false) => break,
                Err(e) => out.push(Err(e.to_string())),
            }
        }
        out
    }

    #[tokio::test]
    async fn splits_lines() {
        let got = read_all(b"a\nbb\r\nccc", 10).await;
        assert_eq!(
            got,
            vec![Ok("a\n".into()), Ok("bb\r\n".into()), Ok("ccc".into())]
        );
    }

    #[tokio::test]
    async fn refuses_long_lines() {
        let got = read_all(b"12345\nok\n", 4).await;
        assert_eq!(got[0], Err("line longer than 4 bytes".into()));
        assert_eq!(got[1], Ok("ok\n".into()));
        let got = read_all(b"1234\n1234\r\n", 4).await;
        assert_eq!(got, vec![Ok("1234\n".into()), Ok("1234\r\n".into())]);
        let got = read_all(b"12345\r\nok", 4).await;
        assert_eq!(got[0], Err("line longer than 4 bytes".into()));
        assert_eq!(got[1], Ok("ok".into()));
    }

    #[tokio::test]
    async fn long_lines_without_newline_stop_early() {
        let input = vec![b'x'; 100_000];
        let got = read_all(&input, 10).await;
        assert!(matches!(got.first(), Some(Err(_))));
    }
}
