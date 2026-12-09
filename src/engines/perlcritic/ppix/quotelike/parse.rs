//! `PPIx::QuoteLike->new`.

use super::enclosed::{is_word, match_delimited, matching_delimiter, skip_space};
use super::interpolation::interpolation;
use super::{Class, QuoteLike, Source, Token};

const ILLEGAL_FIRST: &[u8] = b"Tokenizer found illegal first characters";
const NO_INDENTATION: &[u8] = b"No indentation string found";

/// `_stringify_source` for a `PPI::Element`.
fn stringify(source: Source<'_>) -> Vec<u8> {
    match source {
        Source::Content(content) => content.to_vec(),
        Source::HereDoc {
            content,
            body,
            terminator,
        } => {
            let mut s = content.to_vec();
            s.push(b'\n');
            s.extend_from_slice(body);
            s.extend_from_slice(terminator);
            // $terminator =~ s/ (?<= \n ) \z /\n/smx
            if terminator.last() == Some(&b'\n') {
                s.push(b'\n');
            }
            s
        }
    }
}

/// The `q`, `qq` or `qx` of `m/ \A \s* ( q [qx]? ) ( \s* ) ( . ) /`:
/// the end of the type, the end of the gap and the delimiter's position.
struct QuoteStart {
    /// Where the type starts.
    start: usize,
    /// Where the type ends and the gap starts.
    type_end: usize,
    /// Where the gap ends; the delimiter is the byte there.
    gap_end: usize,
}

/// `\s* ( . )` at `from`, with the backtracking of `\s*` when nothing but
/// white space is left.
fn gap_and_delimiter(s: &[u8], from: usize) -> Option<usize> {
    let g = skip_space(s, from);
    if g < s.len() {
        Some(g)
    } else if g > from {
        Some(g - 1)
    } else {
        None
    }
}

/// `m/ \A \s* ( q [qx]? ) ( \s* ) ( . ) /smx`.
fn match_quote_start(s: &[u8]) -> Option<QuoteStart> {
    let start = skip_space(s, 0);
    if s.get(start) != Some(&b'q') {
        return None;
    }
    if matches!(s.get(start + 1), Some(b'q' | b'x'))
        && let Some(gap_end) = gap_and_delimiter(s, start + 2)
    {
        return Some(QuoteStart {
            start,
            type_end: start + 2,
            gap_end,
        });
    }
    let gap_end = gap_and_delimiter(s, start + 1)?;
    Some(QuoteStart {
        start,
        type_end: start + 1,
        gap_end,
    })
}

/// The pieces of `m/ \A \s* ( << ) ( \s* ) ( ~? ) ( \s* ) ( ... ) \n /`.
struct HereDocStart {
    /// `$2`.
    gap: (usize, usize),
    /// `$3`.
    indented: (usize, usize),
    /// `$4`.
    gap2: (usize, usize),
    /// `$5`, the start delimiter.
    delim: (usize, usize),
    /// Where the match ends, after the new line.
    end: usize,
}

/// `m/ \A \s* ( << ) ( \s* ) ( ~? ) ( \s* ) ( [\\]? \w+ | $match_sq |
/// $match_dq | $match_bt ) \n /smx`.
fn match_heredoc_start(s: &[u8]) -> Option<HereDocStart> {
    let start = skip_space(s, 0);
    if s.get(start..start + 2) != Some(b"<<") {
        return None;
    }
    let gap_start = start + 2;
    let gap_end = skip_space(s, gap_start);
    let tilde_end = gap_end + usize::from(s.get(gap_end) == Some(&b'~'));
    let name_start = skip_space(s, tilde_end);
    let token_end = if let quote @ (b'\'' | b'"' | b'`') = *s.get(name_start)? {
        match_delimited(s, name_start, quote)?
    } else {
        let mut p = name_start + usize::from(s.get(name_start) == Some(&b'\\'));
        let word_start = p;
        while s.get(p).is_some_and(|&c| is_word(c)) {
            p += 1;
        }
        if p == word_start {
            return None;
        }
        p
    };
    if s.get(token_end) != Some(&b'\n') {
        return None;
    }
    Some(HereDocStart {
        gap: (gap_start, gap_end),
        indented: (gap_end, tilde_end),
        gap2: (tilde_end, name_start),
        delim: (name_start, token_end),
        end: token_end + 1,
    })
}

/// `_unquote`.
fn unquote(s: &[u8]) -> Vec<u8> {
    let mut s = s;
    if matches!(s.first(), Some(b'\'' | b'"')) {
        s = &s[1..s.len() - 1];
    }
    let mut out = Vec::with_capacity(s.len());
    for (i, &c) in s.iter().enumerate() {
        if c == b'\\' && i + 1 < s.len() {
            continue;
        }
        out.push(c);
    }
    out
}

/// `$content =~ s/ ^ ( [ \t]* ) \Q$end_delim\E \n? \z //smx`: where the
/// match starts and what `$1` is.
fn find_terminator<'a>(content: &'a [u8], end_delim: &[u8]) -> Option<(usize, &'a [u8])> {
    let mut line = 0;
    loop {
        let blanks = content[line..]
            .iter()
            .take_while(|&&c| c == b' ' || c == b'\t')
            .count();
        for k in (0..=blanks).rev() {
            if let Some(rest) = content[line + k..].strip_prefix(end_delim)
                && (rest.is_empty() || rest == b"\n")
            {
                return Some((line, &content[line..line + k]));
            }
        }
        // `^` under /m does not match after a trailing new line.
        let next = content[line..].iter().position(|&c| c == b'\n')? + line + 1;
        if next >= content.len() {
            return None;
        }
        line = next;
    }
}

/// `$end_delim = __matching_delimiter( $start_delim ); if ( $end_delim eq
/// substr $content, -1 ) { chop $content } else { $end_delim = '' }`.
fn chop_end_delimiter(content: &mut &[u8], start: u8) -> Vec<u8> {
    let end = matching_delimiter(start);
    if content.last() == Some(&end) {
        *content = &content[..content.len() - 1];
        vec![end]
    } else {
        Vec::new()
    }
}

/// The state of the parse that `_remove_here_doc_indentation` reads.
struct Indentation<'a>(Option<&'a [u8]>);

impl Indentation<'_> {
    /// `_remove_here_doc_indentation`: string pieces as `[class, content]`.
    fn remove(&self, string: &[u8], ignore_first: bool) -> Vec<Token> {
        let Some(indent) = self.0.filter(|i| !i.is_empty()) else {
            return vec![Token::new(Class::String, string.to_vec())];
        };
        let mut ignore_first = ignore_first;
        let mut out = Vec::new();
        for piece in string.split_inclusive(|&c| c == b'\n') {
            if ignore_first {
                out.push(Token::new(Class::String, piece.to_vec()));
                ignore_first = false;
            } else if piece == b"\n" {
                out.push(Token::new(Class::String, piece.to_vec()));
            } else if let Some(rest) = piece.strip_prefix(indent) {
                out.push(Token::new(Class::Whitespace, indent.to_vec()));
                out.push(Token::new(Class::String, rest.to_vec()));
            } else {
                out.push(Token::with_error(
                    Class::Unknown,
                    piece.to_vec(),
                    NO_INDENTATION,
                ));
            }
        }
        out
    }
}

/// `_merge_strings`.
fn merge_strings(tokens: Vec<Token>) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::with_capacity(tokens.len());
    for token in tokens {
        if let Some(last) = out.last_mut()
            && matches!(token.class, Class::String | Class::Whitespace)
            && last.class == token.class
        {
            last.content.extend_from_slice(&token.content);
        } else {
            out.push(token);
        }
    }
    out
}

/// The children of an interpolating string.
fn interpolating_children(content: &[u8], indentation: &Indentation<'_>) -> Vec<Token> {
    let mut kids: Vec<Token> = Vec::new();
    let mut pos = 0;
    while pos < content.len() {
        let rest = &content[pos..];
        let first = rest[0];
        if first == b'\\' && rest.get(1).is_some_and(|c| b"ULulQEF".contains(c)) {
            kids.push(Token::new(Class::Control, rest[..2].to_vec()));
            pos += 2;
        } else if rest.starts_with(b"\\N{")
            && let Some(close) = rest[3..].iter().position(|&c| c == b'}')
            && close > 0
        {
            let seq = rest[..close + 4].to_vec();
            let name = &rest[3..3 + close];
            if name.iter().any(|&c| c == b'$' || c == b'@') {
                let error = [&b"Unknown charname '"[..], name, b"'"].concat();
                kids.push(Token::with_error(Class::Unknown, seq, &error));
            } else {
                kids.push(Token::new(Class::String, seq));
            }
            pos += close + 4;
        } else if first == b'$' || first == b'@' {
            let mut len = 1;
            if rest.get(len) == Some(&b'#') {
                len += 1;
            }
            while rest.get(len) == Some(&b'$') {
                len += 1;
            }
            let (tokens, end) = interpolation(content, pos + len, &rest[..len]);
            kids.extend(tokens);
            pos = end;
        } else {
            let len = if first == b'\\' {
                if rest.len() < 2 {
                    break;
                }
                2
            } else {
                rest.iter()
                    .take_while(|&&c| c != b'\\' && c != b'$' && c != b'@')
                    .count()
            };
            let ignore_first = kids
                .last()
                .is_some_and(|t| t.class != Class::String || !t.content.ends_with(b"\n"));
            kids.extend(indentation.remove(&rest[..len], ignore_first));
            pos += len;
        }
    }
    merge_strings(kids)
}

/// The outcome of the `q`, `qq` and `qx` branch.
enum QuoteHead<'a> {
    /// The string does not start like that.
    NoMatch,
    /// `ILLEGAL_FIRST`.
    Illegal,
    /// A parsed head.
    Found(Head<'a>),
}

/// What precedes the content of a string, and what follows it.
struct Head<'a> {
    /// `$self->{interpolates}`.
    interpolates: bool,
    /// The content between the delimiters.
    content: &'a [u8],
    /// `$self->{indentation}` of an indented here-document.
    indentation: Option<Vec<u8>>,
    /// `$self->{type}`.
    type_tokens: Vec<Token>,
    /// `$self->{start}`.
    start_tokens: Vec<Token>,
    /// `$self->{finish}`.
    finish_tokens: Vec<Token>,
}

/// The `q`, `qq` and `qx` branch of `new`.
fn quote_head(s: &[u8]) -> QuoteHead<'_> {
    let Some(q) = match_quote_start(s) else {
        return QuoteHead::NoMatch;
    };
    let kind = &s[q.start..q.type_end];
    let gap = &s[q.type_end..q.gap_end];
    let delim = s[q.gap_end];
    if gap.is_empty() && is_word(delim) {
        return QuoteHead::Illegal;
    }
    let mut content = &s[q.gap_end + 1..];
    let end_delim = chop_end_delimiter(&mut content, delim);
    let mut type_tokens = vec![Token::new(Class::Structure, kind.to_vec())];
    if !gap.is_empty() {
        type_tokens.push(Token::new(Class::Whitespace, gap.to_vec()));
    }
    QuoteHead::Found(Head {
        interpolates: kind == b"qq" || (kind == b"qx" && delim != b'\''),
        content,
        indentation: None,
        type_tokens,
        start_tokens: vec![Token::new(Class::Delimiter, vec![delim])],
        finish_tokens: vec![Token::new(Class::Delimiter, end_delim)],
    })
}

/// The here-document branch of `new`.
fn heredoc_head(s: &[u8]) -> Option<Head<'_>> {
    let h = match_heredoc_start(s)?;
    let start_delim = &s[h.delim.0..h.delim.1];
    let mut content = &s[h.end..];
    let mut end_delim = unquote(start_delim);
    let mut indentation = None;
    if let Some((at, indent)) = find_terminator(content, &end_delim) {
        if h.indented.1 > h.indented.0 {
            indentation = Some(indent.to_vec());
        }
        content = &content[..at];
    } else {
        end_delim.clear();
    }
    let mut type_tokens = vec![Token::new(Class::Structure, b"<<".to_vec())];
    for (range, class) in [
        (h.gap, Class::Whitespace),
        (h.indented, Class::Structure),
        (h.gap2, Class::Whitespace),
    ] {
        if range.1 > range.0 {
            type_tokens.push(Token::new(class, s[range.0..range.1].to_vec()));
        }
    }
    Some(Head {
        interpolates: !matches!(start_delim.first(), Some(b'\\' | b'\'')),
        content,
        indentation,
        type_tokens,
        start_tokens: vec![
            Token::new(Class::Delimiter, start_delim.to_vec()),
            Token::new(Class::Whitespace, b"\n".to_vec()),
        ],
        finish_tokens: vec![
            Token::new(Class::Delimiter, end_delim),
            Token::new(Class::Whitespace, b"\n".to_vec()),
        ],
    })
}

/// The `` ` ``, `'`, `"` and `<` branch of `new`.
fn plain_head(s: &[u8]) -> Option<Head<'_>> {
    let start = skip_space(s, 0);
    let delim = *s.get(start).filter(|c| b"`'\"<".contains(c))?;
    let mut content = &s[start + 1..];
    let end_delim = chop_end_delimiter(&mut content, delim);
    Some(Head {
        interpolates: delim != b'\'',
        content,
        indentation: None,
        type_tokens: vec![Token::new(Class::Structure, Vec::new())],
        start_tokens: vec![Token::new(Class::Delimiter, vec![delim])],
        finish_tokens: vec![Token::new(Class::Delimiter, end_delim)],
    })
}

/// `PPIx::QuoteLike->new( $element )`, which for a `PPI::Element` source
/// always returns an object.
#[must_use]
pub fn parse(source: Source<'_>) -> QuoteLike {
    let string = stringify(source);
    let s = string.as_slice();
    let head = match quote_head(s) {
        QuoteHead::Found(found) => Some(found),
        QuoteHead::Illegal => None,
        QuoteHead::NoMatch => heredoc_head(s).or_else(|| plain_head(s)),
    };
    let Some(head) = head else {
        return QuoteLike {
            tokens: vec![Token::with_error(Class::Unknown, string, ILLEGAL_FIRST)],
            interpolates: false,
        };
    };

    let indent = Indentation(head.indentation.as_deref());
    let mut children = if head.interpolates {
        interpolating_children(head.content, &indent)
    } else if head.content.is_empty() {
        Vec::new()
    } else {
        merge_strings(indent.remove(head.content, false))
    };
    if let Some(i) = head.indentation.as_ref().filter(|i| !i.is_empty()) {
        children.push(Token::new(Class::Whitespace, i.clone()));
    }

    let mut tokens = head.type_tokens;
    tokens.extend(head.start_tokens);
    tokens.extend(children);
    tokens.extend(head.finish_tokens);
    QuoteLike {
        tokens,
        interpolates: head.interpolates,
    }
}
