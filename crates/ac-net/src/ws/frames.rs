//! Reads WebSocket frame headers from the raw bytes an unauthenticated
//! peer sends, so a frame that announces more than the peer's allowance
//! closes the connection at its header.
//!
//! Without this, tungstenite reserves room for the whole announced payload
//! (up to the 16 MiB frame limit) as soon as it reads the header, and the
//! connection would only close once the allowance's worth of bytes had
//! arrived, or at the handshake deadline.

/// The longest frame header: 2 bytes, 8 of extended length, 4 of mask.
const MAX_HEADER: usize = 14;

/// Where the peer is in its stream of frames.
#[derive(Debug, Default)]
pub(crate) struct FrameScan {
    head: [u8; MAX_HEADER],
    /// Header bytes collected so far (0 between frames).
    have: usize,
    /// Payload bytes of the current frame still to come.
    payload: u64,
}

impl FrameScan {
    /// Follows `bytes`, which the peer sent when it had `left` bytes of its
    /// allowance. Returns `false` when a frame header announces a payload
    /// larger than the allowance leaves after that header.
    pub(crate) fn feed(&mut self, mut bytes: &[u8], mut left: usize) -> bool {
        while !bytes.is_empty() {
            if self.payload > 0 {
                let n = usize::try_from(self.payload)
                    .unwrap_or(usize::MAX)
                    .min(bytes.len());
                self.payload -= n as u64;
                bytes = bytes.get(n..).unwrap_or_default();
                left = left.saturating_sub(n);
                continue;
            }
            let Some((&b, rest)) = bytes.split_first() else {
                break;
            };
            if let Some(slot) = self.head.get_mut(self.have) {
                *slot = b;
            }
            self.have += 1;
            bytes = rest;
            left = left.saturating_sub(1);
            if let Some(len) = self.announced() {
                self.have = 0;
                if len > left as u64 {
                    return false;
                }
                self.payload = len;
            }
        }
        true
    }

    /// The payload length, once the whole header has been seen.
    fn announced(&self) -> Option<u64> {
        if self.have < 2 {
            return None;
        }
        let b1 = self.head[1];
        let ext = match b1 & 0x7f {
            126 => 2,
            127 => 8,
            _ => 0,
        };
        let mask = if b1 & 0x80 == 0 { 0 } else { 4 };
        if self.have < 2 + ext + mask {
            return None;
        }
        Some(match ext {
            0 => u64::from(b1 & 0x7f),
            2 => u64::from(u16::from_be_bytes([self.head[2], self.head[3]])),
            _ => {
                let mut n = [0u8; 8];
                n.copy_from_slice(&self.head[2..10]);
                u64::from_be_bytes(n)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(len: u64) -> Vec<u8> {
        let mut h = vec![0x81];
        if len < 126 {
            h.push(0x80 | len as u8);
        } else if len < 65536 {
            h.push(0x80 | 126);
            h.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            h.push(0x80 | 127);
            h.extend_from_slice(&len.to_be_bytes());
        }
        h.extend_from_slice(&[1, 2, 3, 4]);
        h
    }

    #[test]
    fn frames_within_the_allowance_pass() {
        let mut s = FrameScan::default();
        let mut bytes = Vec::new();
        for len in [0u64, 5, 125, 126, 300, 70_000] {
            bytes.extend(header(len));
            bytes.extend(std::iter::repeat_n(b'x', len as usize));
        }
        // Fed one byte at a time, as a slow peer would send it.
        let mut left = 1 << 20;
        for b in &bytes {
            assert!(s.feed(std::slice::from_ref(b), left));
            left -= 1;
        }
        assert_eq!((s.have, s.payload), (0, 0));
    }

    #[test]
    fn a_header_announcing_too_much_is_refused() {
        let mut s = FrameScan::default();
        let h = header(1000);
        // An 8-byte header: the 1000-byte frame needs 1008 in all.
        assert!(!s.feed(&h, 1007));
        let mut s = FrameScan::default();
        assert!(s.feed(&h, 1008));
        // The 64-bit form, split across reads.
        let mut s = FrameScan::default();
        let h = header(16 << 20);
        assert!(s.feed(&h[..5], 65536));
        assert!(!s.feed(&h[5..], 65531));
    }

    #[test]
    fn the_allowance_left_counts_earlier_frames() {
        let mut s = FrameScan::default();
        let mut bytes = header(100);
        bytes.extend([b'x'; 100]);
        bytes.extend(header(100));
        // 106 for the first frame, 6 for the second header: 88 left.
        assert!(!s.feed(&bytes, 200));
    }
}
