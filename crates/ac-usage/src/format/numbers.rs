//! Scalar formatting rules. Every rule here is restated in
//! `format-vectors.json` so the TypeScript and Lua clients can implement
//! the same thing and test against the same cases.
//!
//! Rounding is done the same way in every language: floating-point rules
//! compute `floor(x * 10^d + 0.5)` in IEEE double precision (which gives the
//! same bits in Rust, JavaScript and Lua), integer rules use integer
//! arithmetic.

/// Shown for a value that was not reported. Never zero.
pub const DASH: &str = "—";

/// An integer with a comma between groups of three digits: `18,234`.
pub fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// [`count`] of a value that may be missing.
pub fn count_opt(n: Option<u64>) -> String {
    n.map_or_else(|| DASH.to_owned(), count)
}

const UNITS: [(u128, &str); 4] = [
    (1_000, "k"),
    (1_000_000, "M"),
    (1_000_000_000, "B"),
    (1_000_000_000_000, "T"),
];

/// A token count in a few characters: `950`, `1.5k`, `18k`, `1M`.
///
/// Below 1000 the number itself. Otherwise the largest unit (k, M, B, T)
/// not above the number; below 10 units one decimal rounded half up with a
/// trailing `.0` dropped, else whole units rounded half up; a result of 1000
/// units moves to the next unit.
pub fn compact(n: u64) -> String {
    let n = u128::from(n);
    if n < 1_000 {
        return n.to_string();
    }
    let mut i = UNITS.iter().rposition(|(u, _)| n >= *u).unwrap_or(0);
    loop {
        let (u, suffix) = UNITS[i];
        let tenths = (n * 10 + u / 2) / u;
        if tenths < 100 {
            return if tenths % 10 == 0 {
                format!("{}{suffix}", tenths / 10)
            } else {
                format!("{}.{}{suffix}", tenths / 10, tenths % 10)
            };
        }
        let whole = (n + u / 2) / u;
        if whole >= 1_000 && i + 1 < UNITS.len() {
            i += 1;
            continue;
        }
        return format!("{whole}{suffix}");
    }
}

/// [`compact`] of a value that may be missing.
pub fn compact_opt(n: Option<u64>) -> String {
    n.map_or_else(|| DASH.to_owned(), compact)
}

/// A US dollar amount: `$1,234.57`, `$0.50`, `$0.0421`, `<$0.0001`.
///
/// From one dollar up: cents, `floor(a * 100 + 0.5)`, with thousands
/// separators. Below one dollar: ten-thousandths, `floor(a * 10000 + 0.5)`,
/// with trailing zeros dropped down to two decimals. A positive amount that
/// rounds to zero is `<$0.0001`; zero is `$0.00`. A negative amount is the
/// positive one with a leading `-`; a value that is not a finite number is a
/// dash.
pub fn money(amount: f64) -> String {
    if !amount.is_finite() {
        return DASH.to_owned();
    }
    if amount < 0.0 {
        return format!("-{}", money(-amount));
    }
    let cents = (amount * 100.0 + 0.5).floor();
    if cents >= 100.0 {
        let cents = cents as u64;
        return format!("${}.{:02}", count(cents / 100), cents % 100);
    }
    let t = (amount * 10_000.0 + 0.5).floor() as u64;
    if t == 0 {
        return if amount == 0.0 {
            "$0.00".to_owned()
        } else {
            "<$0.0001".to_owned()
        };
    }
    let mut frac = format!("{t:04}");
    while frac.len() > 2 && frac.ends_with('0') {
        frac.pop();
    }
    format!("$0.{frac}")
}

/// `used` as a share of `size`: `5%`, `<1%`, `100%`. Rounded half up with
/// integers: `floor((200 * used + size) / (2 * size))`. A positive share
/// that rounds to zero is `<1%`; a size of zero is a dash.
pub fn percent(used: u64, size: u64) -> String {
    if size == 0 {
        return DASH.to_owned();
    }
    let (used, size) = (u128::from(used), u128::from(size));
    let pct = (200 * used + size) / (2 * size);
    if pct == 0 && used > 0 {
        "<1%".to_owned()
    } else {
        format!("{pct}%")
    }
}

/// Milliseconds as `0s`, `<1s`, `45s`, `1m 21s`, `2m`, `1h 5m`, `3h`.
/// Units below the second-largest shown are dropped, not rounded.
pub fn duration(ms: u64) -> String {
    if ms == 0 {
        return "0s".to_owned();
    }
    if ms < 1_000 {
        return "<1s".to_owned();
    }
    let s = ms / 1_000;
    if s < 60 {
        return format!("{s}s");
    }
    let (m, s) = (s / 60, s % 60);
    if m < 60 {
        return if s == 0 {
            format!("{m}m")
        } else {
            format!("{m}m {s}s")
        };
    }
    let (h, m) = (m / 60, m % 60);
    if m == 0 {
        format!("{h}h")
    } else {
        format!("{h}h {m}m")
    }
}

/// `n` followed by a noun, singular for one: `1 file`, `3 files`.
pub fn plural(n: u64, singular: &str, plural: &str) -> String {
    format!("{} {}", count(n), if n == 1 { singular } else { plural })
}
