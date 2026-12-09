//! `PPIx::QuoteLike::_interpolation` and its helpers: what follows a `$` or
//! `@` inside an interpolating string.

use super::enclosed::{is_word, match_enclosed};
use super::{Class, Token};

const MISMATCHED_DELIM: &[u8] = b"Tokenizer found mismatched delimiters";
const NO_INTERPOLATION: &[u8] = b"Sigil without interpolation";

/// Perl's `[[:alpha:]_]` on a byte string.
const fn is_alpha_or_underscore(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_'
}

/// The punctuation class of `VARIABLE_RE`: `[[:punct:]]` less `@` and `*`.
const fn is_variable_punct(c: u8) -> bool {
    matches!(
        c,
        b'-' | b'!'
            | b'"'
            | b'#'
            | b'$'
            | b'%'
            | b'&'
            | b'\''
            | b'('
            | b')'
            | b'+'
            | b','
            | b'.'
            | b'/'
            | b':'
            | b';'
            | b'<'
            | b'='
            | b'>'
            | b'?'
            | b'['
            | b'\\'
            | b']'
            | b'^'
            | b'_'
            | b'`'
            | b'{'
            | b'|'
            | b'}'
            | b'~'
    )
}

/// `m/ \G ( VARIABLE_RE ) /`: the length of the variable name at `pos`.
fn match_variable(s: &[u8], pos: usize) -> Option<usize> {
    let b = s.get(pos..)?;
    let &first = b.first()?;
    if is_alpha_or_underscore(first) {
        let mut i = 1;
        loop {
            while b.get(i).is_some_and(|&c| is_word(c)) {
                i += 1;
            }
            if b.get(i..i + 2) == Some(b"::")
                && b.get(i + 2).is_some_and(|&c| is_alpha_or_underscore(c))
            {
                i += 3;
            } else {
                return Some(i);
            }
        }
    }
    if first == b'^'
        && b.get(1)
            .is_some_and(|&c| c.is_ascii_uppercase() || c == b'_')
    {
        return Some(2);
    }
    if first.is_ascii_digit() {
        return Some(b.iter().take_while(|c| c.is_ascii_digit()).count());
    }
    is_variable_punct(first).then_some(1)
}

/// `_match_postderef`: the end of a postfix dereference at `pos`.
fn match_postderef(s: &[u8], pos: usize) -> Option<usize> {
    if s.get(pos..pos + 2) != Some(b"->") {
        return None;
    }
    let q = pos + 2;
    let (sigil_len, subscripts) = if s.get(q..q + 2) == Some(b"$#") {
        (2, false)
    } else {
        match s.get(q) {
            Some(b'$') => (1, false),
            Some(b'@') => (1, true),
            _ => return None,
        }
    };
    let r = q + sigil_len;
    if s.get(r) == Some(&b'*') {
        return Some(r + 1);
    }
    if subscripts && let Some(&open) = s.get(r).filter(|&&c| c == b'[' || c == b'{') {
        return match_enclosed(s, r, open, &mut |_| true);
    }
    None
}

/// `_interpolation`: the tokens for the sigil `s[..pos]` (already consumed:
/// `sigil`) and whatever follows it at `pos`, and the position after them.
pub fn interpolation(s: &[u8], pos: usize, sigil: &[u8]) -> (Vec<Token>, usize) {
    let with_sigil = |tail: &[u8]| [sigil, tail].concat();
    if s.get(pos) == Some(&b'{') {
        // `@{[ ... ]}` only differs in an attribute of the token.
        return match_enclosed(s, pos, b'{', &mut |_| true).map_or_else(
            || {
                let unknown =
                    Token::with_error(Class::Unknown, with_sigil(&s[pos..]), MISMATCHED_DELIM);
                (vec![unknown], s.len())
            },
            |end| {
                let token = Token::new(Class::Interpolation, with_sigil(&s[pos..end]));
                (vec![token], end)
            },
        );
    }
    if let Some(len) = match_variable(s, pos) {
        let mut interp = with_sigil(&s[pos..pos + len]);
        let mut p = pos + len;
        loop {
            let (lead, q) = if s.get(p..p + 2) == Some(b"->") {
                (&b"->"[..], p + 2)
            } else {
                (&b""[..], p)
            };
            let Some(&open) = s.get(q).filter(|&&c| c == b'[' || c == b'{') else {
                break;
            };
            if let Some(end) = match_enclosed(s, q, open, &mut |_| true) {
                interp.extend_from_slice(lead);
                interp.extend_from_slice(&s[q..end]);
                p = end;
            } else {
                return (
                    vec![
                        Token::new(Class::Interpolation, interp),
                        Token::with_error(Class::Unknown, s[q..].to_vec(), MISMATCHED_DELIM),
                    ],
                    s.len(),
                );
            }
        }
        if let Some(end) = match_postderef(s, p) {
            interp.extend_from_slice(&s[p..end]);
            p = end;
        }
        return (vec![Token::new(Class::Interpolation, interp)], p);
    }
    match sigil {
        b"$$" => (vec![Token::new(Class::Interpolation, sigil.to_vec())], pos),
        b"$" if s.get(pos) == Some(&b'@') => (
            vec![Token::new(Class::Interpolation, b"$@".to_vec())],
            pos + 1,
        ),
        b"@" => (vec![Token::new(Class::String, sigil.to_vec())], pos),
        _ => (
            vec![Token::with_error(
                Class::Unknown,
                sigil.to_vec(),
                NO_INTERPOLATION,
            )],
            pos,
        ),
    }
}
