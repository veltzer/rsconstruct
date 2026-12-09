//! `PPIx::QuoteLike::Utils::__match_enclosed` and `__matching_delimiter`,
//! written as scanners instead of regular expressions.

use std::collections::HashSet;

/// `__matching_delimiter`: the closing bracket of `left`, or `left` itself.
pub const fn matching_delimiter(left: u8) -> u8 {
    match left {
        b'(' => b')',
        b'[' => b']',
        b'{' => b'}',
        b'<' => b'>',
        other => other,
    }
}

/// Perl's `\s` on a byte string (ASCII white space, vertical tab included).
pub const fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// Perl's `\w` on a byte string.
pub const fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// The index of the first byte at or after `pos` that is not white space.
pub fn skip_space(s: &[u8], pos: usize) -> usize {
    let mut p = pos;
    while s.get(p).is_some_and(|&c| is_space(c)) {
        p += 1;
    }
    p
}

/// `m/ \G $re /` for `$re = __match_enclosed( $left )` with `$left` one of
/// `( [ { <`, followed by a rest of the pattern.
///
/// The regular expression is `Regexp::Common`'s balanced match: `L`, then any
/// number of `(?>[^\\LR]+)`, `(?>\$[LR])`, `(?>\\.)` or a recursive match,
/// then `R`. Perl backtracks into it, so when `accept` refuses the end of
/// a match the next way of matching is tried. Returns the end of the first
/// match `accept` takes. The only choice in the pattern is a lone `$` right
/// before a bracket, which the first alternative takes as one character of
/// a run (the bracket then counts) and the second as an escaped bracket.
pub fn match_enclosed(
    s: &[u8],
    pos: usize,
    left: u8,
    accept: &mut dyn FnMut(usize) -> bool,
) -> Option<usize> {
    if s.get(pos) != Some(&left) {
        return None;
    }
    let right = matching_delimiter(left);
    let is_bracket = |c: u8| c == left || c == right;
    let mut choices: Vec<(usize, usize)> = Vec::new();
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    let mut p = pos + 1;
    let mut depth = 1_usize;
    loop {
        let matched = loop {
            let Some(&c) = s.get(p) else { break false };
            if c == b'\\' {
                if p + 1 >= s.len() {
                    break false;
                }
                p += 2;
            } else if c == left {
                depth += 1;
                p += 1;
            } else if c == right {
                depth -= 1;
                p += 1;
                if depth == 0 {
                    break accept(p);
                }
            } else if c == b'$' && s.get(p + 1).is_some_and(|&n| is_bracket(n)) {
                // A state reached before has already failed completely.
                if !seen.insert((p, depth)) {
                    break false;
                }
                choices.push((p, depth));
                p += 1;
            } else {
                p += 1;
                while s.get(p).is_some_and(|&n| n != b'\\' && !is_bracket(n)) {
                    p += 1;
                }
            }
        };
        if matched {
            return Some(p);
        }
        let (at, d) = choices.pop()?;
        p = at + 2;
        depth = d;
    }
}

/// `m/ \G $re /` for `$re = __match_enclosed( $quote )` with a quote
/// character: `Regexp::Common`'s delimited match, whose only match is the one
/// ending at the first quote that no backslash escapes. Returns its end.
pub fn match_delimited(s: &[u8], pos: usize, quote: u8) -> Option<usize> {
    if s.get(pos) != Some(&quote) {
        return None;
    }
    let mut p = pos + 1;
    loop {
        let &c = s.get(p)?;
        if c == quote {
            return Some(p + 1);
        }
        if c == b'\\' {
            if p + 1 >= s.len() {
                return None;
            }
            p += 2;
        } else {
            p += 1;
        }
    }
}
