//! Canonical forms of literals and tokens (SPEC §6.2d).
//!
//! Every function here is pure and total: when a literal cannot be decoded
//! safely, the caller falls back to the raw text, which can only make two
//! spellings compare *different*, never wrongly equal.

use std::fmt::Write;

/// Canonical label of a decoded string value: double quotes, with `\`, `"`
/// and control characters escaped.
pub(crate) fn encode_str(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 || c == '\u{7f}' => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Decodes a JavaScript/TypeScript string literal including its quotes.
pub(crate) fn decode_js_string(raw: &str) -> Option<String> {
    let quote = raw.chars().next()?;
    if quote != '\'' && quote != '"' {
        return None;
    }
    let inner = raw.strip_prefix(quote)?.strip_suffix(quote)?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'b' => out.push('\u{8}'),
            'f' => out.push('\u{c}'),
            'v' => out.push('\u{b}'),
            '0' if !chars.peek().is_some_and(char::is_ascii_digit) => out.push('\0'),
            // Legacy octal escapes and `\8`, `\9`: not decoded.
            '0'..='9' => return None,
            'x' => {
                let hex: String = chars.by_ref().take(2).collect();
                out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
            }
            'u' => out.push(decode_js_unicode_escape(&mut chars)?),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
            }
            '\n' | '\u{2028}' | '\u{2029}' => {}
            other => out.push(other),
        }
    }
    Some(out)
}

fn decode_js_unicode_escape(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Option<char> {
    if chars.peek() == Some(&'{') {
        chars.next();
        let mut hex = String::new();
        for c in chars.by_ref() {
            if c == '}' {
                return char::from_u32(u32::from_str_radix(&hex, 16).ok()?);
            }
            hex.push(c);
        }
        return None;
    }
    let hex: String = chars.by_ref().take(4).collect();
    let unit = u32::from_str_radix(&hex, 16).ok()?;
    if (0xD800..0xDC00).contains(&unit) {
        // High surrogate: must be followed by `\uDC00`..`\uDFFF`.
        if chars.next()? != '\\' || chars.next()? != 'u' {
            return None;
        }
        let low_hex: String = chars.by_ref().take(4).collect();
        let low = u32::from_str_radix(&low_hex, 16).ok()?;
        if !(0xDC00..0xE000).contains(&low) {
            return None;
        }
        return char::from_u32(0x10000 + ((unit - 0xD800) << 10) + (low - 0xDC00));
    }
    char::from_u32(unit)
}

/// Canonical label of a JavaScript/TypeScript numeric literal.
///
/// All JS numbers are IEEE-754 doubles, so every non-BigInt literal is
/// rendered as the shortest round-trip form of its `f64` value. BigInts keep
/// their `n` suffix. Legacy octal literals (`017`) are left raw.
pub(crate) fn js_number(raw: &str) -> String {
    let lower = strip_underscores(raw).to_ascii_lowercase();
    if let Some(body) = lower.strip_suffix('n') {
        return match parse_int(body) {
            Some(value) => format!("{value}n"),
            None => lower,
        };
    }
    if lower.len() > 1 && lower.starts_with('0') && lower.bytes().all(|b| b.is_ascii_digit()) {
        return raw.to_string();
    }
    if let Some(value) = parse_radix_prefixed(&lower) {
        // u128 -> f64 rounds to nearest, exactly like the JS engine does.
        return format_f64(value as f64);
    }
    match lower.parse::<f64>() {
        Ok(value) => format_f64(value),
        Err(_) => raw.to_string(),
    }
}

/// A decoded Python string literal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PyStr {
    pub bytes: bool,
    pub value: String,
}

impl PyStr {
    pub(crate) fn label(&self) -> String {
        if self.bytes {
            format!("b{}", encode_str(&self.value))
        } else {
            encode_str(&self.value)
        }
    }
}

/// Decodes a Python string literal with prefix and quotes. f-strings are
/// accepted only when the caller knows they contain no interpolation.
pub(crate) fn decode_py_string(raw: &str) -> Option<PyStr> {
    let prefix_len = raw.find(['\'', '"'])?;
    let prefix = raw[..prefix_len].to_ascii_lowercase();
    if !prefix.chars().all(|c| matches!(c, 'r' | 'b' | 'u' | 'f')) {
        return None;
    }
    let rest = &raw[prefix_len..];
    let inner = ["\"\"\"", "'''", "\"", "'"].iter().find_map(|q| {
        (rest.len() >= 2 * q.len() && rest.starts_with(q) && rest.ends_with(q))
            .then(|| &rest[q.len()..rest.len() - q.len()])
    })?;
    let bytes = prefix.contains('b');
    let mut value = if prefix.contains('r') {
        inner.to_string()
    } else {
        decode_py_escapes(inner, bytes)?
    };
    if prefix.contains('f') {
        value = value.replace("{{", "{").replace("}}", "}");
    }
    Some(PyStr { bytes, value })
}

fn decode_py_escapes(inner: &str, bytes: bool) -> Option<String> {
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let Some(e) = chars.next() else {
            out.push('\\');
            break;
        };
        match e {
            '\n' => {}
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
            }
            '\\' | '\'' | '"' => out.push(e),
            'a' => out.push('\u{7}'),
            'b' => out.push('\u{8}'),
            'f' => out.push('\u{c}'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'v' => out.push('\u{b}'),
            '0'..='7' => {
                let mut octal = String::from(e);
                while octal.len() < 3 && chars.peek().is_some_and(|c| ('0'..='7').contains(c)) {
                    octal.push(chars.next()?);
                }
                out.push(char::from_u32(u32::from_str_radix(&octal, 8).ok()?)?);
            }
            'x' => {
                let hex: String = chars.by_ref().take(2).collect();
                out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
            }
            'u' | 'U' if !bytes => {
                let len = if e == 'u' { 4 } else { 8 };
                let hex: String = chars.by_ref().take(len).collect();
                out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
            }
            // `\N{NAME}` needs the Unicode name database: not decoded.
            'N' if !bytes => return None,
            other => {
                // Unknown escapes keep the backslash in Python.
                out.push('\\');
                out.push(other);
            }
        }
    }
    Some(out)
}

/// Canonical label of a Python numeric literal. The type prefix (`int:`,
/// `float:`, `complex:`) keeps `1` and `1.0` distinct.
pub(crate) fn py_number(raw: &str) -> String {
    let lower = strip_underscores(raw).to_ascii_lowercase();
    if let Some(imag) = lower.strip_suffix('j') {
        return match imag.parse::<f64>() {
            Ok(value) => format!("complex:{}", format_f64(value)),
            Err(_) => format!("complex:{imag}"),
        };
    }
    let is_float = !lower.starts_with("0x") && lower.contains(['.', 'e']);
    if is_float {
        return match lower.parse::<f64>() {
            Ok(value) => format!("float:{}", format_f64(value)),
            Err(_) => format!("float:{lower}"),
        };
    }
    match parse_int(&lower) {
        Some(value) => format!("int:{value}"),
        None => format!("int:{lower}"),
    }
}

/// Decodes a Go string literal: interpreted (`"..."`) or raw (`` `...` ``).
///
/// Go strings are byte sequences, so `\xc3\xa9`, `é` and `é` are the
/// same string. The result is the canonical label of the bytes when they are
/// valid UTF-8; otherwise `None` and the caller keeps the raw text.
pub(crate) fn go_string(raw: &str) -> Option<String> {
    if let Some(inner) = raw.strip_prefix('`').and_then(|r| r.strip_suffix('`')) {
        // Carriage returns are discarded from raw strings (Go spec).
        return Some(encode_str(&inner.replace('\r', "")));
    }
    let inner = raw.strip_prefix('"')?.strip_suffix('"')?;
    let mut out: Vec<u8> = Vec::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            let mut buf = [0; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            continue;
        }
        match go_escape(&mut chars, '"')? {
            GoEscape::Byte(b) => out.push(b),
            GoEscape::Char(c) => {
                let mut buf = [0; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
    }
    String::from_utf8(out).ok().map(|s| encode_str(&s))
}

/// Canonical label of a Go rune literal: its code point, so `'a'`, `'\x61'`
/// and `'a'` are equal. The `rune:` prefix keeps it apart from `97`,
/// which has a different default type.
pub(crate) fn go_rune(raw: &str) -> Option<String> {
    let inner = raw.strip_prefix('\'')?.strip_suffix('\'')?;
    let mut chars = inner.chars().peekable();
    let value = match chars.next()? {
        '\\' => match go_escape(&mut chars, '\'')? {
            GoEscape::Byte(b) => u32::from(b),
            GoEscape::Char(c) => c as u32,
        },
        c => c as u32,
    };
    chars.next().is_none().then(|| format!("rune:{value}"))
}

enum GoEscape {
    /// `\x..` and octal escapes denote single bytes.
    Byte(u8),
    Char(char),
}

/// Decodes one escape after the backslash. `quote` is the only quote that
/// may be escaped (`"` in strings, `'` in runes).
fn go_escape(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    quote: char,
) -> Option<GoEscape> {
    let hex = |chars: &mut std::iter::Peekable<std::str::Chars<'_>>, n: usize| {
        let digits: String = chars.by_ref().take(n).collect();
        (digits.len() == n)
            .then(|| u32::from_str_radix(&digits, 16).ok())
            .flatten()
    };
    Some(match chars.next()? {
        'a' => GoEscape::Char('\u{7}'),
        'b' => GoEscape::Char('\u{8}'),
        'f' => GoEscape::Char('\u{c}'),
        'n' => GoEscape::Char('\n'),
        'r' => GoEscape::Char('\r'),
        't' => GoEscape::Char('\t'),
        'v' => GoEscape::Char('\u{b}'),
        '\\' => GoEscape::Char('\\'),
        c if c == quote => GoEscape::Char(c),
        'x' => GoEscape::Byte(u8::try_from(hex(chars, 2)?).ok()?),
        'u' => GoEscape::Char(char::from_u32(hex(chars, 4)?)?),
        'U' => GoEscape::Char(char::from_u32(hex(chars, 8)?)?),
        first @ '0'..='7' => {
            let rest: String = chars.by_ref().take(2).collect();
            let digits = format!("{first}{rest}");
            if digits.len() != 3 {
                return None;
            }
            GoEscape::Byte(u8::try_from(u32::from_str_radix(&digits, 8).ok()?).ok()?)
        }
        _ => return None,
    })
}

/// Canonical label of a Go numeric literal (`int_literal`, `float_literal`
/// or `imaginary_literal`, given as `kind`).
///
/// Go constants are exact, so floats are not rounded to `f64`: the label is
/// the exact decimal value (`1.5e3` and `1500.0` are `float:15e2`). Integers
/// with a leading `0` are octal. The prefix keeps `1` (an `int`) and `1.0`
/// (a `float64`) apart.
pub(crate) fn go_number(kind: &str, raw: &str) -> String {
    let lower = strip_underscores(raw).to_ascii_lowercase();
    match kind {
        "imaginary_literal" => {
            let body = lower.strip_suffix('i').unwrap_or(&lower);
            // `0123i` is decimal for backward compatibility (Go spec).
            let value =
                if body.starts_with("0x") || body.starts_with("0o") || body.starts_with("0b") {
                    parse_radix_prefixed(body).map(|v| v.to_string())
                } else {
                    exact_decimal(body)
                };
            format!("imag:{}", value.unwrap_or_else(|| body.to_string()))
        }
        "float_literal" => {
            let value = (!lower.starts_with("0x"))
                .then(|| exact_decimal(&lower))
                .flatten();
            format!("float:{}", value.unwrap_or(lower))
        }
        _ => {
            let value = if lower.len() > 1
                && lower.starts_with('0')
                && lower.bytes().all(|b| b.is_ascii_digit())
            {
                u128::from_str_radix(&lower[1..], 8).ok()
            } else {
                parse_int(&lower)
            };
            match value {
                Some(value) => format!("int:{value}"),
                None => format!("int:{lower}"),
            }
        }
    }
}

/// Exact canonical form of a decimal number `digits[.digits][e[+-]digits]`:
/// significant digits and a power of ten (`15e2`), or `0`.
fn exact_decimal(lower: &str) -> Option<String> {
    let (mantissa, exponent) = match lower.split_once('e') {
        Some((m, e)) => (m, e.parse::<i64>().ok()?),
        None => (lower, 0),
    };
    let (int_part, frac_part) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if !(int_part.bytes().all(|b| b.is_ascii_digit())
        && frac_part.bytes().all(|b| b.is_ascii_digit()))
        || int_part.len() + frac_part.len() == 0
    {
        return None;
    }
    let digits = format!("{int_part}{frac_part}");
    let mut exponent = exponent.checked_sub(i64::try_from(frac_part.len()).ok()?)?;
    let digits = digits.trim_start_matches('0');
    let trimmed = digits.trim_end_matches('0');
    if trimmed.is_empty() {
        return Some("0".to_string());
    }
    exponent = exponent.checked_add(i64::try_from(digits.len() - trimmed.len()).ok()?)?;
    Some(format!("{trimmed}e{exponent}"))
}

/// Canonical label of a Rust string literal (`"..."`, `r#"..."#`, `b"..."`,
/// `br"..."`, `c"..."`): its decoded value, so escapes and raw spellings
/// of the same text are equal. Byte strings get a `b` prefix and C strings
/// a `c` prefix, since their types differ from `&str`.
pub(crate) fn rust_string(raw: &str) -> Option<String> {
    let (prefix, rest) = match raw.as_bytes().first()? {
        b'b' => ("b", &raw[1..]),
        b'c' => ("c", &raw[1..]),
        _ => ("", raw),
    };
    let bytes = if let Some(raw_body) = rest.strip_prefix('r') {
        let hashes = raw_body.len() - raw_body.trim_start_matches('#').len();
        let body = raw_body[hashes..].strip_prefix('"')?;
        let body = body.strip_suffix(&"#".repeat(hashes))?.strip_suffix('"')?;
        // Rust source is normalized to `\n` line endings.
        body.replace("\r\n", "\n").into_bytes()
    } else {
        let inner = rest.strip_prefix('"')?.strip_suffix('"')?;
        rust_unescape(inner, true)?
    };
    let text = match String::from_utf8(bytes) {
        Ok(text) => encode_str(&text),
        // Bytes that are not UTF-8 (`b"\xff"`): spell every byte.
        Err(e) => {
            let mut out = String::from("[");
            for b in e.into_bytes() {
                let _ = write!(out, "{b},");
            }
            out.push(']');
            out
        }
    };
    Some(format!("{prefix}{text}"))
}

/// Canonical label of a Rust character or byte literal: its code point,
/// with a `char:` or `byte:` prefix, so `'A'`, `'\x41'` and `'\u{41}'` are
/// equal and `b'A'` (a `u8`) is not.
pub(crate) fn rust_char(raw: &str) -> Option<String> {
    let (prefix, rest) = match raw.strip_prefix('b') {
        Some(rest) => ("byte", rest),
        None => ("char", raw),
    };
    let inner = rest.strip_prefix('\'')?.strip_suffix('\'')?;
    let bytes = rust_unescape(inner, false)?;
    let text = String::from_utf8(bytes.clone()).ok();
    let value = match text.as_deref().map(|t| {
        let mut chars = t.chars();
        (chars.next(), chars.next())
    }) {
        Some((Some(c), None)) => c as u32,
        _ if bytes.len() == 1 => u32::from(bytes[0]),
        _ => return None,
    };
    Some(format!("{prefix}:{value}"))
}

/// Decodes the escapes of a Rust string or character body. `\` before a
/// line break skips the break and the whitespace after it (strings only).
fn rust_unescape(inner: &str, string: bool) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                continue;
            }
            let mut buf = [0; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            continue;
        }
        match chars.next()? {
            'n' => out.push(b'\n'),
            'r' => out.push(b'\r'),
            't' => out.push(b'\t'),
            '\\' => out.push(b'\\'),
            '0' => out.push(0),
            '\'' => out.push(b'\''),
            '"' => out.push(b'"'),
            'x' => {
                let digits: String = chars.by_ref().take(2).collect();
                out.push(u8::from_str_radix(&digits, 16).ok()?);
            }
            'u' => {
                if chars.next()? != '{' {
                    return None;
                }
                let mut digits = String::new();
                loop {
                    match chars.next()? {
                        '}' => break,
                        '_' => {}
                        d => digits.push(d),
                    }
                }
                let c = char::from_u32(u32::from_str_radix(&digits, 16).ok()?)?;
                let mut buf = [0; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
            '\n' | '\r' if string => {
                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                    chars.next();
                }
            }
            _ => return None,
        }
    }
    Some(out)
}

const RUST_INT_SUFFIXES: &[&str] = &[
    "u128", "usize", "u16", "u32", "u64", "u8", "i128", "isize", "i16", "i32", "i64", "i8",
];

/// Canonical label of a Rust integer or float literal: the value and the
/// type suffix, if any (`0x1F`, `31` and `3_1` are `int:31`; `1u8` is
/// `int:1:u8`; `1.5e3` and `1500.0` are `float:15e2`). Floats keep their
/// exact decimal value, like Go constants.
pub(crate) fn rust_number(kind: &str, raw: &str) -> String {
    let lower = strip_underscores(raw).to_ascii_lowercase();
    let radix = lower.starts_with("0x") || lower.starts_with("0o") || lower.starts_with("0b");
    let int_suffix = RUST_INT_SUFFIXES
        .iter()
        .find(|s| lower.ends_with(**s) && lower.len() > s.len());
    let float_suffix = ["f32", "f64"]
        .iter()
        .find(|s| !radix && lower.ends_with(**s) && lower.len() > s.len());
    let suffixed = |label: String, suffix: Option<&&str>| match suffix {
        Some(s) => format!("{label}:{s}"),
        None => label,
    };
    if kind == "float_literal" || float_suffix.is_some() {
        let body = float_suffix.map_or(lower.as_str(), |s| &lower[..lower.len() - s.len()]);
        let body = body.strip_suffix('.').unwrap_or(body);
        let value = exact_decimal(body).unwrap_or_else(|| body.to_string());
        return suffixed(format!("float:{value}"), float_suffix);
    }
    let body = int_suffix.map_or(lower.as_str(), |s| &lower[..lower.len() - s.len()]);
    let value = parse_int(body).map_or_else(|| body.to_string(), |v| v.to_string());
    suffixed(format!("int:{value}"), int_suffix)
}

/// Applies the JSX whitespace rules: lines are trimmed at line breaks,
/// whitespace-only lines are removed and the rest joined with one space.
/// An empty result means the text node carries no content.
pub(crate) fn jsx_text(raw: &str) -> String {
    let lines: Vec<&str> = raw.split('\n').collect();
    let last = lines.len() - 1;
    let mut parts = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let mut line = line.trim_end_matches('\r');
        if i > 0 {
            line = line.trim_start_matches([' ', '\t']);
        }
        if i < last {
            line = line.trim_end_matches([' ', '\t']);
        }
        if !line.is_empty() {
            parts.push(line);
        }
    }
    parts.join(" ")
}

/// True if `name` can be written as an unquoted JS property name.
pub(crate) fn is_js_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
        && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '$')
}

fn strip_underscores(raw: &str) -> String {
    raw.chars().filter(|&c| c != '_').collect()
}

fn parse_radix_prefixed(lower: &str) -> Option<u128> {
    let (radix, digits) = if let Some(d) = lower.strip_prefix("0x") {
        (16, d)
    } else if let Some(d) = lower.strip_prefix("0o") {
        (8, d)
    } else {
        let d = lower.strip_prefix("0b")?;
        (2, d)
    };
    u128::from_str_radix(digits, radix).ok()
}

fn parse_int(lower: &str) -> Option<u128> {
    parse_radix_prefixed(lower).or_else(|| lower.parse::<u128>().ok())
}

/// Shortest round-trip rendering of a double, never in exponent form.
fn format_f64(value: f64) -> String {
    format!("{value}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_literals() {
        let label = |raw: &str| rust_string(raw).expect("decodable");
        assert_eq!(label(r#""a\"b""#), label(r###"r#"a"b"#"###));
        assert_eq!(label(r#""\x41\u{42}\n""#), label("\"AB\n\""));
        assert_eq!(label("\"one \\\n    two\""), label("\"one two\""));
        assert_ne!(label(r#""x""#), label(r#"b"x""#));
        assert_ne!(label(r#"b"x""#), label(r#"c"x""#));
        assert_eq!(label(r#"b"x""#), label(r#"br"x""#));
        assert_eq!(label(r#"b"\xff""#), "b[255,]");
        assert_eq!(rust_char("'A'"), rust_char(r"'\x41'"));
        assert_eq!(rust_char("'A'"), rust_char(r"'\u{41}'"));
        assert_eq!(rust_char("'A'").as_deref(), Some("char:65"));
        assert_eq!(rust_char("b'A'").as_deref(), Some("byte:65"));
        assert_eq!(rust_number("integer_literal", "0x1F"), "int:31");
        assert_eq!(rust_number("integer_literal", "3_1"), "int:31");
        assert_eq!(rust_number("integer_literal", "1_u8"), "int:1:u8");
        assert_eq!(rust_number("integer_literal", "0xffu8"), "int:255:u8");
        assert_ne!(
            rust_number("integer_literal", "1"),
            rust_number("integer_literal", "1u64")
        );
        assert_eq!(
            rust_number("float_literal", "1.5e3"),
            rust_number("float_literal", "1500.0")
        );
        assert_eq!(
            rust_number("float_literal", "1."),
            rust_number("float_literal", "1.0")
        );
        assert_eq!(rust_number("integer_literal", "2f32"), "float:2e0:f32");
        assert_eq!(rust_number("float_literal", "2.0_f32"), "float:2e0:f32");
        assert_ne!(
            rust_number("float_literal", "1.0"),
            rust_number("integer_literal", "1")
        );
    }

    fn js_label(raw: &str) -> String {
        encode_str(&decode_js_string(raw).expect("decodable"))
    }

    #[test]
    fn js_strings_ignore_quote_style_and_escapes() {
        assert_eq!(js_label("'foo'"), js_label("\"foo\""));
        assert_eq!(js_label(r"'it\'s'"), js_label("\"it's\""));
        assert_eq!(js_label(r#""say \"hi\"""#), js_label(r#"'say "hi"'"#));
        assert_eq!(js_label(r"'\x41B\u{43}'"), js_label("'ABC'"));
        assert_eq!(js_label(r"'😀'"), js_label("'\u{1F600}'"));
        assert_eq!(js_label("'a\\\nb'"), js_label("'ab'"));
        assert_eq!(js_label(r"'\q'"), js_label("'q'"));
        assert_ne!(js_label(r"'\n'"), js_label(r"'n'"));
        assert_eq!(decode_js_string(r"'\01'"), None);
        assert_eq!(decode_js_string(r"'\uD83D'"), None);
    }

    #[test]
    fn js_numbers_compare_by_value() {
        assert_eq!(js_number("0xFF"), "255");
        assert_eq!(js_number("0XFF"), "255");
        assert_eq!(js_number("255"), "255");
        assert_eq!(js_number("2.55e2"), "255");
        assert_eq!(js_number("1_000"), "1000");
        assert_eq!(js_number("0b1010"), "10");
        assert_eq!(js_number("0o17"), "15");
        assert_eq!(js_number("1.0"), "1");
        assert_eq!(js_number(".5"), "0.5");
        assert_eq!(js_number("1e21"), js_number("1000000000000000000000"));
        assert_eq!(js_number("10n"), "10n");
        assert_eq!(js_number("0x10n"), "16n");
        assert_ne!(js_number("10n"), js_number("10"));
        // Legacy octal stays raw: `017` is 15 in sloppy mode, not 17.
        assert_eq!(js_number("017"), "017");
        assert_ne!(js_number("017"), js_number("17"));
    }

    #[test]
    fn python_strings() {
        let label = |raw: &str| decode_py_string(raw).expect("decodable").label();
        assert_eq!(label("'a'"), label("\"a\""));
        assert_eq!(label("'''a'''"), label("\"a\""));
        assert_eq!(label("u'a'"), label("'a'"));
        assert_eq!(label(r"r'\n'"), label(r"'\\n'"));
        assert_eq!(label(r"'\x41\101A'"), label("'AAA'"));
        assert_eq!(label(r"'\d'"), label(r"r'\d'"));
        assert_eq!(label("f'{{x}}'"), label("'{x}'"));
        assert_eq!(label("B'x'"), label("b\"x\""));
        assert_ne!(label("b'x'"), label("'x'"));
        assert_eq!(decode_py_string(r"'\N{BULLET}'"), None);
    }

    #[test]
    fn python_numbers_keep_their_type() {
        assert_eq!(py_number("0xFF"), "int:255");
        assert_eq!(py_number("255"), "int:255");
        assert_eq!(py_number("1_000"), "int:1000");
        assert_eq!(py_number("0O17"), "int:15");
        assert_eq!(py_number("1e3"), "float:1000");
        assert_eq!(py_number("1000.0"), "float:1000");
        assert_eq!(py_number("2j"), "complex:2");
        assert_eq!(py_number("0xE"), "int:14");
        assert_ne!(py_number("1"), py_number("1.0"));
        assert_ne!(py_number("2"), py_number("2j"));
    }

    #[test]
    fn jsx_whitespace() {
        assert_eq!(jsx_text("\n    hello\n  "), "hello");
        assert_eq!(jsx_text("hello"), "hello");
        assert_eq!(jsx_text("\n  hello\n  world\n"), "hello world");
        assert_eq!(jsx_text(" a b "), " a b ");
        assert_eq!(jsx_text("\n   \n"), "");
    }

    #[test]
    fn identifiers() {
        assert!(is_js_identifier("abc"));
        assert!(is_js_identifier("$x_1"));
        assert!(!is_js_identifier("a-b"));
        assert!(!is_js_identifier("1a"));
        assert!(!is_js_identifier(""));
    }

    #[test]
    fn encoding_escapes_control_characters() {
        assert_eq!(encode_str("a\"b\\c\n"), r#""a\"b\\c\u{a}""#);
    }

    #[test]
    fn go_numbers_are_exact() {
        assert_eq!(go_number("float_literal", "1.5e3"), "float:15e2");
        assert_eq!(go_number("float_literal", "1500."), "float:15e2");
        assert_eq!(go_number("float_literal", "0.0"), "float:0");
        assert_eq!(go_number("float_literal", ".25E-1"), "float:25e-3");
        assert_eq!(go_number("float_literal", "0x1p-2"), "float:0x1p-2");
        assert_eq!(go_number("int_literal", "0"), "int:0");
        assert_eq!(go_number("int_literal", "0755"), "int:493");
        assert_eq!(go_number("int_literal", "0O755"), "int:493");
        assert_eq!(go_number("imaginary_literal", "0123i"), "imag:123e0");
        assert_eq!(go_number("imaginary_literal", "0x10i"), "imag:16");
    }

    #[test]
    fn go_strings_and_runes() {
        assert_eq!(go_string(r#""\101\x42C""#).as_deref(), Some("\"ABC\""));
        assert_eq!(go_string("`a\r\nb`").as_deref(), Some("\"a\\u{a}b\""));
        // Invalid UTF-8 bytes and unknown escapes keep the raw text.
        assert_eq!(go_string(r#""\xff""#), None);
        assert_eq!(go_string(r#""\q""#), None);
        assert_eq!(go_rune(r"'\''").as_deref(), Some("rune:39"));
        assert_eq!(go_rune(r"'\377'").as_deref(), Some("rune:255"));
        assert_eq!(go_rune("'ab'"), None);
    }
}
