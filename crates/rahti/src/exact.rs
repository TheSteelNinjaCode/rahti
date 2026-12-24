//! Integers a browser cannot hold.
//!
//! JavaScript has one kind of number, exact up to 2^53 − 1. A larger integer
//! arrives with its last digits changed, in valid JSON and with no error on
//! either side, so an id read back names another row. A development server
//! reads what it sends and says so in `cargo rahti status`
//! (`note[rounded-integer]`); a release build holds none of this.

use std::sync::Mutex;

#[cfg(test)]
#[path = "tests/exact.rs"]
mod tests;

/// The largest integer a JavaScript number holds with every one below it.
const MAX_SAFE: u128 = (1 << 53) - 1;

/// Whether what the server sends is being read. Asked first by a caller that
/// would have to write the JSON for it.
pub(crate) fn watching() -> bool {
    cfg!(debug_assertions) && super::dev::recording()
}

/// Read one value on its way to a browser. `sent` is how it travels, and `T`
/// what the application handed over.
pub(crate) fn notice<T: ?Sized>(sent: &'static str, json: &str) {
    /// The most distinct places a process writes down.
    const MAX_PLACES: usize = 64;
    static SEEN: Mutex<Vec<(&'static str, &'static str, String)>> = Mutex::new(Vec::new());

    if !watching() {
        return;
    }
    let Some((field, number)) = rounded(json) else {
        return;
    };
    let place = (sent, std::any::type_name::<T>(), field);
    {
        let Ok(mut seen) = SEEN.lock() else {
            return;
        };
        if seen.len() >= MAX_PLACES || seen.contains(&place) {
            return;
        }
        seen.push(place.clone());
    }
    super::dev::record_rounded(place.0, place.1, &place.2, number);
}

/// The first integer in `json` past the limit, and the field it is in:
/// `orders[].id`, or nothing for a value that is the number itself.
fn rounded(json: &str) -> Option<(String, &str)> {
    /// What an open object or array is read under.
    enum Open<'a> {
        Object(&'a str),
        Array,
    }
    let bytes = json.as_bytes();
    let mut open: Vec<Open> = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let from = at;
        match bytes[at] {
            b'"' => {
                at += 1;
                while at < bytes.len() && bytes[at] != b'"' {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                at += 1;
                if bytes.get(at) == Some(&b':')
                    && let Some(Open::Object(key)) = open.last_mut()
                {
                    *key = &json[from + 1..at - 1];
                }
            }
            b'{' => {
                open.push(Open::Object(""));
                at += 1;
            }
            b'[' => {
                open.push(Open::Array);
                at += 1;
            }
            b'}' | b']' => {
                open.pop();
                at += 1;
            }
            b'-' | b'0'..=b'9' => {
                while at < bytes.len()
                    && matches!(bytes[at], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
                {
                    at += 1;
                }
                let number = &json[from..at];
                let digits = number.strip_prefix('-').unwrap_or(number);
                // Sixteen digits is the shortest number past the limit, and a
                // number with a fraction or an exponent was never exact.
                if digits.len() >= 16
                    && digits.bytes().all(|byte| byte.is_ascii_digit())
                    && digits.parse::<u128>().is_ok_and(|value| value > MAX_SAFE)
                {
                    let mut field = String::new();
                    for part in &open {
                        match part {
                            Open::Array => field.push_str("[]"),
                            Open::Object(key) => {
                                if !field.is_empty() {
                                    field.push('.');
                                }
                                field.push_str(key);
                            }
                        }
                    }
                    return Some((field, number));
                }
            }
            _ => at += 1,
        }
    }
    None
}
