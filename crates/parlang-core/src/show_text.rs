//! Text forms of the built-in `Show` instances (TM-8b).
//!
//! Both evaluators expose these through the base-typed reserved primitives
//! `$show_len`, `$show_at`, `$show_str_len` and `$show_str_at`; generated
//! code builds the `List Char` result from a length and per-index chars.
//! The string primitive `$show_string` ([`SHOW_STRING`]) instead returns the
//! whole quoted text of a `List Char` at once (see [`string_text`]).

/// The shape of a built-in `Show` text primitive: `Some((indexed, in_string))`
/// for `$show_len`, `$show_at`, `$show_str_len` and `$show_str_at`, where
/// `indexed` means the primitive takes an `Int` index as its second argument
/// and `in_string` means its subject is a `Char` escaped inside a shown
/// string; `None` for any other name.
#[must_use]
pub fn prim_shape(name: &str) -> Option<(bool, bool)> {
    match name {
        "$show_len" => Some((false, false)),
        "$show_at" => Some((true, false)),
        "$show_str_len" => Some((false, true)),
        "$show_str_at" => Some((true, true)),
        _ => None,
    }
}

/// The reserved name of the native string `show` primitive
/// `$show_string q xs`: `q` is the one-char string `"\""` whose constructor
/// names the result reuses, and `xs` is the `List Char` to show. It is not a
/// text primitive, so [`prim_shape`] returns `None` for it.
pub const SHOW_STRING: &str = "$show_string";

/// The `show` text of a string given as its chars: a double quote, each char
/// escaped by [`string_char_text`], then a closing double quote.
#[must_use]
pub fn string_text(chars: &[char]) -> String {
    let mut out = String::from("\"");
    for c in chars {
        out.push_str(&string_char_text(*c));
    }
    out.push('"');
    out
}

/// The `show` text of an `Int`, e.g. `-5`.
#[must_use]
pub fn int_text(n: i64) -> String {
    n.to_string()
}

/// The `show` text of a `Float`: the `f64` `Debug` form (`1.0`, `1e20`, `NaN`, `inf`).
#[must_use]
pub fn float_text(x: f64) -> String {
    format!("{x:?}")
}

/// The `show` text of a `Char` as a quoted literal, escaping newline, tab,
/// carriage return, backslash and single quote.
#[must_use]
pub fn char_text(c: char) -> String {
    let mut out = String::from("'");
    match c {
        '\n' => out.push_str("\\n"),
        '\t' => out.push_str("\\t"),
        '\r' => out.push_str("\\r"),
        '\\' => out.push_str("\\\\"),
        '\'' => out.push_str("\\'"),
        _ => out.push(c),
    }
    out.push('\'');
    out
}

/// `c` as it appears inside a shown string: escapes double quote, backslash,
/// newline, tab and carriage return; a single quote stays raw.
#[must_use]
pub fn string_char_text(c: char) -> String {
    match c {
        '"' => "\\\"".to_string(),
        '\\' => "\\\\".to_string(),
        '\n' => "\\n".to_string(),
        '\t' => "\\t".to_string(),
        '\r' => "\\r".to_string(),
        _ => c.to_string(),
    }
}

/// The number of chars in `text` as an `Int`; `None` if it does not fit.
#[must_use]
pub fn text_len(text: &str) -> Option<i64> {
    i64::try_from(text.chars().count()).ok()
}

/// The char of `text` at `index`; `None` when `index` is negative or out of range.
#[must_use]
pub fn text_at(text: &str, index: i64) -> Option<char> {
    let index = usize::try_from(index).ok()?;
    text.chars().nth(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prim_shapes() {
        assert_eq!(prim_shape("$show_len"), Some((false, false)));
        assert_eq!(prim_shape("$show_at"), Some((true, false)));
        assert_eq!(prim_shape("$show_str_len"), Some((false, true)));
        assert_eq!(prim_shape("$show_str_at"), Some((true, true)));
        assert_eq!(prim_shape("eq"), None);
    }

    #[test]
    fn number_texts() {
        assert_eq!(int_text(-5), "-5");
        assert_eq!(float_text(1.0), "1.0");
        assert_eq!(float_text(2.5), "2.5");
        assert_eq!(float_text(1e20), "1e20");
        assert_eq!(float_text(f64::NAN), "NaN");
        assert_eq!(float_text(f64::INFINITY), "inf");
    }

    #[test]
    fn char_texts() {
        assert_eq!(char_text('a'), "'a'");
        assert_eq!(char_text('\n'), "'\\n'");
        assert_eq!(char_text('\''), "'\\''");
        assert_eq!(char_text('"'), "'\"'");
        assert_eq!(string_char_text('"'), "\\\"");
        assert_eq!(string_char_text('\''), "'");
        assert_eq!(string_char_text('x'), "x");
    }

    #[test]
    fn string_texts() {
        assert_eq!(SHOW_STRING, "$show_string");
        assert_eq!(prim_shape(SHOW_STRING), None);
        assert_eq!(string_text(&[]), "\"\"");
        assert_eq!(string_text(&['h', 'i', '"']), "\"hi\\\"\"");
        assert_eq!(
            string_text(&['\\', '\n', '\t', '\r', '\'']),
            "\"\\\\\\n\\t\\r'\""
        );
    }

    #[test]
    fn text_indexing() {
        assert_eq!(text_len("-5"), Some(2));
        assert_eq!(text_at("-5", 1), Some('5'));
        assert_eq!(text_at("-5", 2), None);
        assert_eq!(text_at("-5", -1), None);
    }
}
