//! `PPIx::QuoteLike::Utils::__normalize_interpolation_for_ppi`.

use std::sync::LazyLock;

use regex::bytes::Regex;

use super::enclosed::{is_space, match_enclosed, skip_space};

/// `$NORMAL_SYMBOL_NAME_RE`.
const NORMAL_SYMBOL_NAME: &str =
    r"(?:(?:::)*'?\w+(?:(?:(?:::)+'?|(?:::)*')\w+)*(?:::)*|[[:punct:]])";

/// `$SIGIL_AND_CAST_RE`.
const SIGIL_AND_CAST: &str = r"(?:\$#\$*|[@$]\$*)";

/// `m/ \A ( SIGIL_AND_CAST ) \s* [{] \s* ( NORMAL ) \s* [}] \z /`.
static BRACED_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?s-u)\A({SIGIL_AND_CAST})\s*[{{]\s*({NORMAL_SYMBOL_NAME})\s*[}}]\z"
    ))
    .expect("a valid pattern")
});

/// `m/ \A ( SIGIL_AND_CAST ) \s+ ( SYMBOL_NAME ) ( .* ) /`.
static SPACED_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?s-u)\A({SIGIL_AND_CAST})\s+(\^\w+|{NORMAL_SYMBOL_NAME})(.*)"
    ))
    .expect("a valid pattern")
});

/// The end of the bracketed text at `pos` that `\s* [}] \z` follows.
fn enclosed_then_close(s: &[u8], pos: usize, open: u8) -> Option<usize> {
    match_enclosed(s, pos, open, &mut |e| {
        let q = skip_space(s, e);
        s.get(q) == Some(&b'}') && q + 1 == s.len()
    })
}

/// `$_ = $1; s/ \A [[(] \s* //; s/ \s* [])] \z //`: the bracketed text with
/// its brackets and the white space just inside them removed.
fn strip_brackets(bracketed: &[u8]) -> Vec<u8> {
    let mut inner = &bracketed[1..];
    while inner.first().is_some_and(|&c| is_space(c)) {
        inner = &inner[1..];
    }
    inner = &inner[..inner.len().saturating_sub(1)];
    while inner.last().is_some_and(|&c| is_space(c)) {
        inner = &inner[..inner.len() - 1];
    }
    inner.to_vec()
}

/// `m/ \A \@ [{] \s* ( $BRACKETED_RE ) \s* [}] \z /`: `@{[ ... ]}`.
fn unwrap_array_block(s: &[u8]) -> Option<Vec<u8>> {
    if s.get(..2) != Some(b"@{") {
        return None;
    }
    let p = skip_space(s, 2);
    let end = enclosed_then_close(s, p, b'[')?;
    Some(strip_brackets(&s[p..end]))
}

/// `m/ \A \$ [{] \s* \\ \s* ( $PARENTHESIZED_RE ) \s* [}] \z /`: `${\( ... )}`.
fn unwrap_scalar_block(s: &[u8]) -> Option<Vec<u8>> {
    if s.get(..2) != Some(b"${") {
        return None;
    }
    let p = skip_space(s, 2);
    if s.get(p) != Some(&b'\\') {
        return None;
    }
    let p = skip_space(s, p + 1);
    let end = enclosed_then_close(s, p, b'(')?;
    Some(strip_brackets(&s[p..end]))
}

/// `__normalize_interpolation_for_ppi`: the text PPI is given for the
/// content of an interpolation.
pub fn normalize_interpolation_for_ppi(s: &[u8]) -> Vec<u8> {
    // "@{[ foo() ]}" => 'foo()'
    if let Some(found) = unwrap_array_block(s) {
        return found;
    }
    // "${\( foo() )}" => 'foo()'
    if let Some(found) = unwrap_scalar_block(s) {
        return found;
    }
    // "${foo}" => '$foo'
    if let Some(caps) = BRACED_NAME.captures(s) {
        return [&caps[1], &caps[2]].concat();
    }
    // "$ foo->{bar}" => '$foo->{bar}'
    if let Some(caps) = SPACED_NAME.captures(s) {
        return [&caps[1], &caps[2], &caps[3]].concat();
    }
    s.to_vec()
}
