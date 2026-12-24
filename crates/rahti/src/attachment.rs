//! The header that names a downloaded file.

use axum::http::HeaderValue;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

#[cfg(test)]
#[path = "tests/attachment.rs"]
mod tests;

/// What RFC 8187 lets an extended value carry unescaped.
const PLAIN: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'!')
    .remove(b'#')
    .remove(b'$')
    .remove(b'&')
    .remove(b'+')
    .remove(b'-')
    .remove(b'.')
    .remove(b'^')
    .remove(b'_')
    .remove(b'`')
    .remove(b'|')
    .remove(b'~');

/// The longest name written, in characters. Longer ones keep their ending,
/// which is what says how to open the file.
const LONGEST: usize = 120;

/// A `Content-Disposition` value that makes a response a download saved as
/// `name`, whatever characters it has.
///
/// `name` may be the one an upload reported: a path in front of it, control
/// characters, and the marks that make a name read backwards are left out, and
/// nothing in it can end the header early. A name with nothing left is
/// `download`.
///
/// ```
/// let header = rahti::attachment("kuitti-ääkköset.pdf");
/// assert_eq!(
///     header.to_str().unwrap(),
///     "attachment; filename=\"kuitti-__kk_set.pdf\"; \
///      filename*=UTF-8''kuitti-%C3%A4%C3%A4kk%C3%B6set.pdf",
/// );
/// ```
pub fn attachment(name: &str) -> HeaderValue {
    let name = shown(name);
    // Every browser reads `filename*`. The plain one is for what does not.
    let plain: String = name
        .chars()
        .map(|c| match c {
            '"' | '\\' | '%' => '_',
            ' '..='~' => c,
            _ => '_',
        })
        .collect();
    let value = if plain == name {
        format!("attachment; filename=\"{plain}\"")
    } else {
        format!(
            "attachment; filename=\"{plain}\"; filename*=UTF-8''{}",
            utf8_percent_encode(&name, PLAIN)
        )
    };
    HeaderValue::from_str(&value).unwrap_or(HeaderValue::from_static("attachment"))
}

/// The name as a person should see it.
fn shown(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let kept: Vec<char> = base.chars().filter(|c| !hidden(*c)).collect();
    let text = shorten(kept);
    let text = text.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if text.is_empty() {
        "download".to_string()
    } else {
        text.to_string()
    }
}

/// A name cut to [`LONGEST`], from the part before its ending.
pub(crate) fn shorten(name: Vec<char>) -> String {
    if name.len() <= LONGEST {
        return name.into_iter().collect();
    }
    let ending = name
        .iter()
        .rposition(|c| *c == '.')
        .filter(|dot| name.len() - dot <= 16)
        .unwrap_or(name.len());
    let (stem, ending) = name.split_at(ending);
    let room = (LONGEST - ending.len()).min(stem.len());
    stem[..room].iter().chain(ending).collect()
}

/// Characters a name shows nothing for: controls, and the marks that turn
/// the text after them around, which make `gpj.exe` read as `exe.jpg`.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}
