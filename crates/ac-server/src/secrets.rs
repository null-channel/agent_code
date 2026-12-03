//! Token secrets and pairing codes, from the operating system's random
//! source. Neither is ever stored: the store keeps only their hashes.

use ac_protocol::ErrorObject;

/// The prefix every token secret starts with.
pub const TOKEN_PREFIX: &str = "act_";

/// Pairing code alphabet: upper-case letters and digits without the ones
/// that are easy to confuse (0/O, 1/I/L).
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
/// Characters in a pairing code (about 40 bits).
const CODE_LEN: usize = 8;

fn random_bytes(buf: &mut [u8]) -> Result<(), ErrorObject> {
    getrandom::fill(buf)
        .map_err(|e| ErrorObject::internal(format!("the system random source failed: {e}")))
}

/// A new token secret: `act_` and 32 random bytes in hex.
pub fn token_secret() -> Result<String, ErrorObject> {
    let mut bytes = [0u8; 32];
    random_bytes(&mut bytes)?;
    let mut s = String::with_capacity(TOKEN_PREFIX.len() + 64);
    s.push_str(TOKEN_PREFIX);
    for b in bytes {
        s.push(char::from(HEX[usize::from(b >> 4)]));
        s.push(char::from(HEX[usize::from(b & 0xf)]));
    }
    Ok(s)
}

const HEX: &[u8; 16] = b"0123456789abcdef";

/// A new pairing code, shown as `XXXX-XXXX`.
pub fn pairing_code() -> Result<String, ErrorObject> {
    // Rejection sampling keeps every character equally likely.
    let limit = (256 / CODE_ALPHABET.len() * CODE_ALPHABET.len()) as u8;
    let mut out = String::with_capacity(CODE_LEN + 1);
    let mut buf = [0u8; 32];
    let mut n = 0;
    while n < CODE_LEN {
        random_bytes(&mut buf)?;
        for b in buf {
            if n == CODE_LEN {
                break;
            }
            if b >= limit {
                continue;
            }
            if n == CODE_LEN / 2 {
                out.push('-');
            }
            out.push(char::from(
                CODE_ALPHABET[usize::from(b) % CODE_ALPHABET.len()],
            ));
            n += 1;
        }
    }
    Ok(out)
}

/// The canonical form of a pairing code as typed: upper case, without
/// spaces or dashes. Codes are hashed in this form.
pub fn normalize_code(code: &str) -> String {
    code.chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .flat_map(char::to_uppercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes() {
        let s = token_secret().unwrap();
        assert!(s.starts_with("act_"));
        assert_eq!(s.len(), 4 + 64);
        assert_ne!(s, token_secret().unwrap());
        let c = pairing_code().unwrap();
        assert_eq!(c.len(), 9);
        assert_eq!(&c[4..5], "-");
        assert_eq!(normalize_code(&c.to_lowercase()).len(), 8);
        assert_eq!(normalize_code(" ab-cd ef "), "ABCDEF");
    }
}
