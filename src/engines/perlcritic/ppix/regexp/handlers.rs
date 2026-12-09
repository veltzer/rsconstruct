//! The `__PPIX_TOKENIZER__regexp` and `__PPIX_TOKENIZER__repl` of the token
//! classes: given the character at the cursor, each says how many characters
//! of its own class to take, or makes the tokens itself.

use super::class::Class;
use super::ppi_glue::Want;
use super::tokenizer::{
    Arg, Die, Mode, Out, Pat, QuantCookie, QuoteFrame, Tokenizer, is_space, is_word,
};

/// Whether the class has a tokenizer for the mode (`->can( $handler )`).
pub fn can_handle(class: Class, mode: Mode) -> bool {
    match mode {
        Mode::Regexp => {
            matches!(
                class,
                Class::TokenLiteral
                    | Class::TokenInterpolation
                    | Class::TokenControl
                    | Class::TokenCharClassSimple
                    | Class::TokenQuantifier
                    | Class::TokenGreediness
                    | Class::TokenCharClassPosix
                    | Class::TokenStructure
                    | Class::TokenAssertion
                    | Class::TokenBackreference
                    | Class::TokenOperator
                    | Class::TokenCode
                    | Class::TokenCondition
            ) || class.isa(Class::TokenGroupType)
        }
        Mode::Repl => matches!(
            class,
            Class::TokenLiteral
                | Class::TokenInterpolation
                | Class::TokenControl
                | Class::TokenBackreference
        ),
        _ => false,
    }
}

/// Run the class's tokenizer on the character.
pub fn run(tok: &mut Tokenizer, class: Class, ch: u8) -> Result<Vec<Out>, Die> {
    match class {
        Class::TokenLiteral => literal(tok, ch),
        Class::TokenInterpolation => interpolation(tok, ch),
        Class::TokenControl => control(tok, ch),
        Class::TokenCharClassSimple => char_class_simple(tok, ch),
        Class::TokenQuantifier => Ok(quantifier(tok, ch)),
        Class::TokenGreediness => Ok(greediness(tok, ch)),
        Class::TokenCharClassPosix => char_class_posix(tok),
        Class::TokenStructure => structure(tok, ch),
        Class::TokenAssertion => assertion(tok, ch),
        Class::TokenBackreference => backreference(tok, ch),
        Class::TokenOperator => operator(tok, ch),
        Class::TokenCode => Ok(code(tok, ch)),
        Class::TokenCondition => Ok(condition(tok)),
        c if c.isa(Class::TokenGroupType) => Ok(group_type(tok, c)),
        _ => Ok(Vec::new()),
    }
}

/// `return $tokenizer->make_token( ... )`: the token, or nothing.
fn made(tok: &mut Tokenizer, len: usize, class: Class) -> Result<Vec<Out>, Die> {
    made_with(tok, len, class, &Arg::default())
}

/// `make_token` with arguments.
fn made_with(tok: &mut Tokenizer, len: usize, class: Class, arg: &Arg) -> Result<Vec<Out>, Die> {
    Ok(tok
        .make_token(len, class, arg)?
        .map(Out::Tok)
        .into_iter()
        .collect())
}

/// `return $accept`: a length, or nothing when there was no match (or the
/// match was empty, which Perl's `grep { $_ }` also drops).
fn length(accept: Option<usize>) -> Vec<Out> {
    accept
        .filter(|&n| n > 0)
        .map(Out::Len)
        .into_iter()
        .collect()
}

/// The `$white_space_re` of `Token::Literal`: a run of whitespace, with
/// `\N{U+0085}` in the class (so byte 0x85 counts).
fn white_run(rem: &[u8]) -> usize {
    rem.iter()
        .take_while(|&&b| is_space(b) || b == 0x85)
        .count()
}

/// `Token::Literal::__PPIX_TOKENIZER__regexp` and `__PPIX_TOKENIZER__repl`.
fn literal(tok: &mut Tokenizer, ch: u8) -> Result<Vec<Out>, Die> {
    if tok.cookies.regex_set {
        if matches!(ch, b'&' | b'+' | b'|' | b'-' | b'^' | b'!') {
            return made(tok, 1, Class::TokenOperator);
        }
        let accept = if tok.cookies.class {
            usize::from(matches!(tok.remainder().first(), Some(b' ' | b'\t')))
        } else {
            white_run(tok.remainder())
        };
        if accept > 0 {
            return made(tok, accept, Class::TokenWhitespace);
        }
        let escaped = escaped(tok, ch)?;
        if !escaped.is_empty() {
            return Ok(escaped);
        }
        if matches!(ch, b'[' | b']' | b'(' | b')' | b'$' | b'\\') {
            return Ok(Vec::new());
        }
        return if tok.cookies.class {
            Ok(vec![Out::Len(1)])
        } else {
            made(tok, 1, Class::TokenUnknown)
        };
    }
    if matches!(ch, b'.' | b'*' | b'?' | b'+' | b'|') {
        return Ok(if tok.cookies.class {
            vec![Out::Len(1)]
        } else {
            Vec::new()
        });
    }
    if ch == b'-' {
        return Ok(if tok.cookies.class {
            Vec::new()
        } else {
            vec![Out::Len(1)]
        });
    }
    let heed_x = tok.mode == Mode::Regexp;
    if heed_x && tok.modifier_count(b'x') > 0 && !tok.cookies.class {
        let accept = white_run(tok.remainder());
        if accept > 0 {
            return made(tok, accept, Class::TokenWhitespace);
        }
        let rem = tok.remainder();
        if rem.first() == Some(&b'#') {
            let line = rem.iter().take_while(|&&b| b != b'\n').count();
            let end = if rem.get(line) == Some(&b'\n') {
                line + 1
            } else {
                line
            };
            return made(tok, end, Class::TokenComment);
        }
    } else if heed_x && tok.modifier_is(b"xx") && tok.cookies.class {
        if matches!(tok.remainder().first(), Some(b' ' | b'\t')) {
            return made(tok, 1, Class::TokenWhitespace);
        }
    } else if ch == b'#' || is_space(ch) {
        return Ok(vec![Out::Len(1)]);
    }
    let escaped = escaped(tok, ch)?;
    if !escaped.is_empty() {
        return Ok(escaped);
    }
    if !matches!(
        ch,
        b'$' | b'@'
            | b'*'
            | b'+'
            | b'?'
            | b'.'
            | b'\\'
            | b'('
            | b')'
            | b'{'
            | b'}'
            | b'['
            | b']'
            | b'^'
            | b'|'
            | b'-'
            | b'#'
    ) {
        return Ok(vec![Out::Len(1)]);
    }
    Ok(Vec::new())
}

/// `Token::Literal::_escaped`.
fn escaped(tok: &mut Tokenizer, ch: u8) -> Result<Vec<Out>, Die> {
    if ch != b'\\' {
        return Ok(Vec::new());
    }
    if let Some(accept) = tok.find_regexp(pat!(r"\A\\([ox])\{([^}]*)\}")) {
        if tok.matched() == b"\\o{}" {
            return made(tok, accept, Class::TokenUnknown);
        }
        return Ok(length(Some(accept)));
    }
    if let Some(accept) = tok.find_regexp(pat!(
        r"\A\\(?:[^\w\s]|[tnrfae]|0[0-7]{0,2}|c[\]\[@A-Za-z\\^_?]|x[0-9A-Fa-f]{0,2}|N\{(?:\}|[^0-9}][^}]*\}))"
    )) {
        if tok.matched() == b"\\N{}" {
            return made(tok, accept, Class::TokenUnknown);
        }
        return Ok(length(Some(accept)));
    }
    Ok(Vec::new())
}

/// `$brkt_interp_re`: how much of the remainder is `${name}`, `@{name}` and
/// the like.
fn brkt_interp(rem: &[u8]) -> Option<usize> {
    pat!(
        r"\A(?:[@$]\$*#?\$*\{(?:[\]\[\-&`'+,^./\;%=:?@$<>,#]|\^?\w+(?:::\w+)*)\}|@\{\w+(?:::\w+)*\})"
    )
    .find(rem)
    .map(|m| m.end())
}

/// `$interp_re`: a zero-width test that a variable may start here.
fn interp_start(rem: &[u8]) -> bool {
    let in_class = |b: u8| {
        is_word(b)
            || matches!(
                b,
                b'-' | b'&'
                    | b'`'
                    | b'\''
                    | b'+'
                    | b'^'
                    | b'.'
                    | b'/'
                    | b'\\'
                    | b'"'
                    | b';'
                    | b'%'
                    | b'='
                    | b'~'
                    | b':'
                    | b'?'
                    | b'!'
                    | b'@'
                    | b'$'
                    | b'<'
                    | b'>'
                    | b'['
                    | b']'
                    | b'{'
                    | b'}'
                    | b','
                    | b'#'
            )
    };
    let at = |i: usize| rem.get(i).copied();
    // [\@\$]? \$ [class]   (the sigil is optional and may be given back)
    if matches!(at(0), Some(b'@' | b'$')) && at(1) == Some(b'$') && at(2).is_some_and(in_class) {
        return true;
    }
    if at(0) == Some(b'$') && at(1).is_some_and(in_class) {
        return true;
    }
    at(0) == Some(b'@') && at(1).is_some_and(|b| is_word(b) || b == b'{')
}

/// `Token::Interpolation::_interpolation`: the length accepted and what to
/// make of it.
fn interpolation_match(tok: &Tokenizer, in_regexp: bool) -> Option<(usize, Want)> {
    if !tok.interpolates() {
        return None;
    }
    let rem = tok.remainder().to_vec();
    if let Some(len) = brkt_interp(&rem).filter(|&n| n > 0) {
        return Some((len, Want::Interpolation));
    }
    if !interp_start(&rem) {
        return None;
    }
    super::ppi_glue::interpolation(&rem, in_regexp).filter(|&(len, _)| len > 0)
}

/// `Token::Interpolation::__PPIX_TOKENIZER__regexp` and `__repl`.
fn interpolation(tok: &mut Tokenizer, ch: u8) -> Result<Vec<Out>, Die> {
    if ch != b'$' && ch != b'@' {
        return Ok(Vec::new());
    }
    let in_regexp = tok.mode == Mode::Regexp;
    if let Some((len, want)) = interpolation_match(tok, in_regexp) {
        let class = match want {
            Want::Interpolation => Class::TokenInterpolation,
            Want::Code => Class::TokenCode,
        };
        return made(tok, len, class);
    }
    if !in_regexp {
        return made(tok, 1, Class::TokenLiteral);
    }
    let alternate = if ch == b'$' && !tok.cookies.class {
        Class::TokenAssertion
    } else {
        Class::TokenLiteral
    };
    made(tok, 1, alternate)
}

/// `Token::Control::__PPIX_TOKENIZER__regexp` and `__repl`.
fn control(tok: &mut Tokenizer, ch: u8) -> Result<Vec<Out>, Die> {
    if tok.mode == Mode::Repl && !tok.interpolates() {
        return Ok(Vec::new());
    }
    if tok.cookies.quote.is_none() {
        tok.cookies.quote = Some(vec![QuoteFrame {
            mask: 0,
            rejects_literal: false,
        }]);
    }
    let rejects = tok
        .cookies
        .quote
        .as_ref()
        .and_then(|q| q.last())
        .is_some_and(|f| f.rejects_literal);
    let reject =
        |tok: &mut Tokenizer, size: usize, class: Option<Class>| -> Result<Vec<Out>, Die> {
            if rejects {
                made(tok, size, class.unwrap_or(Class::TokenLiteral))
            } else {
                Ok(Vec::new())
            }
        };
    if ch != b'\\' {
        return reject(tok, 1, None);
    }
    let control = tok.peek(1);
    let Some(control) = control.filter(|&c| c != b'0') else {
        return reject(tok, 1, Some(Class::TokenUnknown));
    };
    if !matches!(control, b'l' | b'u' | b'L' | b'U' | b'Q' | b'E' | b'F') {
        return reject(tok, 2, None);
    }
    let token = made(tok, 2, Class::TokenControl)?;
    let slot_mask = match control {
        b'Q' => Some(2u8),
        b'U' | b'L' | b'F' => Some(1u8),
        b'E' => Some(0u8),
        _ => None,
    };
    if let (Some(mask), Some(stack)) = (slot_mask, tok.cookies.quote.as_mut()) {
        if mask != 0 {
            let top = stack.last().copied().unwrap_or(QuoteFrame {
                mask: 0,
                rejects_literal: false,
            });
            if mask & top.mask == 0 {
                stack.push(QuoteFrame {
                    mask: top.mask | mask,
                    rejects_literal: mask & 2 != 0,
                });
            }
        } else if stack.len() > 1 {
            stack.pop();
        }
    }
    Ok(token)
}

/// `Token::CharClass::Simple::__PPIX_TOKENIZER__regexp`.
fn char_class_simple(tok: &mut Tokenizer, ch: u8) -> Result<Vec<Out>, Die> {
    let in_class = tok.cookies.class;
    if ch == b'.' {
        if in_class {
            return made(tok, 1, Class::TokenLiteral);
        }
        return Ok(vec![Out::Len(1)]);
    }
    if let Some(accept) = tok.find_regexp(pat!(r"\A\\[wWsSdDvVhHXRNC]")) {
        if in_class {
            match tok.matched() {
                b"\\N" => return made(tok, accept, Class::TokenUnknown),
                b"\\R" => return Ok(Vec::new()),
                _ => {}
            }
        }
        return Ok(length(Some(accept)));
    }
    if let Some(accept) = tok.find_regexp(pat!(
        r"\A\\[Pp](?:\{\s*\^?\w[\w:=\s-]*\}|[CLMNPSZ])|\A\\[Pp]\{\s*na(?:me?)?[:=]/[^/]+/\}|\A\\[Pp]\{\s*[\w\s-]+[:=][^}]+\}"
    )) {
        return Ok(length(Some(accept)));
    }
    if let Some(accept) = tok.find_regexp(pat!(r"\A\\p\{\s*\}")) {
        return made(tok, accept, Class::TokenUnknown);
    }
    Ok(Vec::new())
}

/// `Token::Quantifier::__PPIX_TOKENIZER__regexp`.
fn quantifier(tok: &Tokenizer, ch: u8) -> Vec<Out> {
    if !tok.prior_can_be_quantified() {
        return Vec::new();
    }
    if matches!(ch, b'*' | b'+' | b'?') {
        vec![Out::Len(1)]
    } else {
        Vec::new()
    }
}

/// `Token::Greediness::__PPIX_TOKENIZER__regexp`.
fn greediness(tok: &Tokenizer, ch: u8) -> Vec<Out> {
    if !tok.prior_is_quantifier() {
        return Vec::new();
    }
    if matches!(ch, b'?' | b'+') {
        vec![Out::Len(1)]
    } else {
        Vec::new()
    }
}

/// `Token::CharClass::POSIX::__PPIX_TOKENIZER__regexp`.
fn char_class_posix(tok: &mut Tokenizer) -> Result<Vec<Out>, Die> {
    if !tok.cookies.class && !tok.cookies.regex_set {
        return Ok(Vec::new());
    }
    let rem = tok.remainder();
    if rem.first() != Some(&b'[') {
        return Ok(Vec::new());
    }
    let Some(&punct) = rem.get(1).filter(|&&c| matches!(c, b'.' | b'=' | b':')) else {
        return Ok(Vec::new());
    };
    let mut j = 2;
    let accept = loop {
        if j + 1 >= rem.len() {
            return Ok(Vec::new());
        }
        if rem[j] == punct && rem[j + 1] == b']' {
            break j + 2;
        }
        j += 1;
    };
    let matched = rem[..accept].to_vec();
    tok.set_found(&matched, vec![Some(vec![punct])]);
    let class = if punct == b':' {
        Class::TokenCharClassPosix
    } else {
        Class::TokenCharClassPosixUnknown
    };
    made(tok, accept, class)
}

/// The classes `(` expects to follow.
const AFTER_PAREN: [Class; 9] = [
    Class::TokenGroupTypeModifier,
    Class::TokenGroupTypeNamedCapture,
    Class::TokenGroupTypeAssertion,
    Class::TokenGroupTypeCode,
    Class::TokenGroupTypeBranchReset,
    Class::TokenGroupTypeSubexpression,
    Class::TokenGroupTypeSwitch,
    Class::TokenGroupTypeScriptRun,
    Class::TokenGroupTypeAtomicScriptRun,
];

/// What a recognized `(...)` is made into.
struct Recognized {
    class: Class,
    named: Option<bool>,
    capture: Option<&'static [u8]>,
}

/// `Token::Structure::__PPIX_TOKENIZER__regexp` along with the
/// `__PPIX_TOKEN__recognize` lists of the classes it asks about `(`.
fn structure(tok: &mut Tokenizer, ch: u8) -> Result<Vec<Out>, Die> {
    if !matches!(ch, b'(' | b')' | b'{' | b'}' | b'[' | b']') {
        return Ok(Vec::new());
    }
    if tok.cookies.class {
        if ch != b']' {
            return made(tok, 1, Class::TokenLiteral);
        }
        tok.cookies.class = false;
        return Ok(vec![Out::Len(1)]);
    }
    match ch {
        b'(' => paren(tok),
        b')' => {
            tok.modifier_pop();
            Ok(vec![Out::Len(1)])
        }
        b'{' => {
            if !tok.prior_can_be_quantified() {
                return Ok(vec![Out::Len(1)]);
            }
            let token = made(tok, 1, Class::TokenStructure)?;
            tok.cookies.quant = Some(QuantCookie {
                commas: 0,
                allow_digit: true,
            });
            Ok(token)
        }
        b'}' => {
            if tok.cookies.quant.take().is_none() {
                return Ok(vec![Out::Len(1)]);
            }
            let prior_is_structure = tok
                .prior_significant
                .is_some_and(|p| tok.tree.class(p).isa(Class::TokenStructure));
            if prior_is_structure {
                return Ok(vec![Out::Len(1)]);
            }
            let token = made(tok, 1, Class::TokenStructure)?;
            if let Some(Out::Tok(t)) = token.first() {
                tok.tree.elems[*t].is_quantifier = true;
            }
            Ok(token)
        }
        b'[' => {
            tok.cookies.class = true;
            let mut tokens = made(tok, 1, Class::TokenStructure)?;
            let Some(mut next) = tok.peek(0) else {
                return Ok(tokens);
            };
            if next == b'^' {
                tokens.extend(made(tok, 1, Class::TokenOperator)?);
                let Some(n) = tok.peek(0) else {
                    return Ok(tokens);
                };
                next = n;
            }
            if next == b']' {
                tokens.extend(made(tok, 1, Class::TokenLiteral)?);
            }
            Ok(tokens)
        }
        _ => {
            // `]` outside a class.
            let accept = tok.find_regexp(pat!(r"\A\]\)"));
            if let Some(accept) = accept
                && tok.cookies.regex_set
            {
                tok.cookies.regex_set = false;
                return Ok(vec![Out::Len(accept)]);
            }
            tok.cookies.class = false;
            Ok(vec![Out::Len(1)])
        }
    }
}

/// The `(` branch of `Token::Structure`'s tokenizer.
fn paren(tok: &mut Tokenizer) -> Result<Vec<Out>, Die> {
    let recognize: [(&'static Pat, Recognized); 8] = [
        (
            pat!(r"\A\(\?#[^)]*\)"),
            Recognized {
                class: Class::TokenComment,
                named: None,
                capture: None,
            },
        ),
        (
            pat!(r"\A\(\?[a-z]*-?[a-z]*\)"),
            Recognized {
                class: Class::TokenModifier,
                named: None,
                capture: None,
            },
        ),
        (
            pat!(r"\A\(\?\^[a-z]*\)"),
            Recognized {
                class: Class::TokenModifier,
                named: None,
                capture: None,
            },
        ),
        (
            pat!(r"\A\(\?P=([_A-Za-z]\w*)\)"),
            Recognized {
                class: Class::TokenBackreference,
                named: Some(true),
                capture: None,
            },
        ),
        (
            pat!(r"\A\(\*[A-Z:][^)]*\)"),
            Recognized {
                class: Class::TokenBacktrack,
                named: None,
                capture: None,
            },
        ),
        (
            pat!(r"\A\(\?([-+]?[0-9]+)\)"),
            Recognized {
                class: Class::TokenRecursion,
                named: Some(false),
                capture: None,
            },
        ),
        (
            pat!(r"\A\(\?R\)"),
            Recognized {
                class: Class::TokenRecursion,
                named: Some(false),
                capture: Some(b"0"),
            },
        ),
        (
            pat!(r"\A\(\?(?:&|P>)([_A-Za-z]\w*)\)"),
            Recognized {
                class: Class::TokenRecursion,
                named: Some(true),
                capture: None,
            },
        ),
    ];
    for (re, what) in &recognize {
        if let Some(accept) = tok.find_regexp(re) {
            if accept == 0 {
                continue;
            }
            let arg = Arg {
                is_named: what.named,
                capture: what.capture,
            };
            return made_with(tok, accept, what.class, &arg);
        }
    }
    tok.modifier_duplicate();
    if let Some(accept) = tok.find_regexp(pat!(r"\A\(\?\[")) {
        tok.cookies.regex_set = true;
        let mut args = super::modifier::ModHash::new();
        args.insert(b"x".to_vec(), super::modifier::ModVal::Num(1));
        tok.modifier_modify(&args);
        return Ok(vec![Out::Len(accept)]);
    }
    tok.expect(&AFTER_PAREN);
    Ok(vec![Out::Len(1)])
}

/// `Token::Assertion::__PPIX_TOKENIZER__regexp`.
fn assertion(tok: &mut Tokenizer, ch: u8) -> Result<Vec<Out>, Die> {
    let make = if tok.cookies.class {
        Class::TokenLiteral
    } else {
        Class::TokenAssertion
    };
    if ch == b'^' {
        return made(tok, 1, make);
    }
    if ch != b'\\' {
        return Ok(Vec::new());
    }
    let Some(next) = tok.peek(1) else {
        return Ok(Vec::new());
    };
    if make == Class::TokenAssertion {
        let braced: [(&Pat, Option<Class>); 3] = [
            (pat!(r"\A\\[bB]\{(?:g|gcb|wb|sb)\}"), None),
            (pat!(r"\A\\[bB]\{lb\}"), None),
            (pat!(r"\A\\[bB]\{.*?\}"), Some(Class::TokenUnknown)),
        ];
        for (re, class) in braced {
            if let Some(end) = tok.find_regexp(re) {
                return class.map_or_else(|| Ok(length(Some(end))), |c| made(tok, end, c));
            }
        }
    }
    if next == b'K' && make == Class::TokenAssertion && tok.cookies.lookaround.is_some() {
        return made(tok, 2, make);
    }
    if matches!(next, b'b' | b'B' | b'A' | b'Z' | b'z' | b'G' | b'K') {
        return made(tok, 2, make);
    }
    Ok(Vec::new())
}

/// `Token::Backreference::__PPIX_TOKENIZER__regexp` and `__repl`.
fn backreference(tok: &mut Tokenizer, ch: u8) -> Result<Vec<Out>, Die> {
    if tok.mode == Mode::Repl && !tok.interpolates() {
        return Ok(Vec::new());
    }
    if ch != b'\\' {
        return Ok(Vec::new());
    }
    let recognize: &[(&_, bool)] = if tok.mode == Mode::Repl {
        &[(pat!(r"\A\\([0-9]+)"), false)]
    } else {
        &[
            (
                pat!(r"\A\\(?:([0-9]+)|g(?:(-?[0-9]+)|\{(-?[0-9]+)\}))"),
                false,
            ),
            (
                pat!(r"\A\\(?:g\{([_A-Za-z]\w*)\}|k(?:<([_A-Za-z]\w*)>|'([_A-Za-z]\w*)'))"),
                true,
            ),
        ]
    };
    for &(re, named) in recognize {
        if let Some(accept) = tok.find_regexp(re).filter(|&n| n > 0) {
            let arg = Arg {
                is_named: Some(named),
                capture: None,
            };
            return made_with(tok, accept, Class::TokenBackreference, &arg);
        }
    }
    Ok(Vec::new())
}

/// `Token::Operator::__PPIX_TOKENIZER__regexp`.
fn operator(tok: &mut Tokenizer, ch: u8) -> Result<Vec<Out>, Die> {
    let treat_as_literal = |tok: &Tokenizer, id: Option<usize>| {
        id.is_some_and(|id| {
            let c = tok.tree.class(id);
            c.isa(Class::TokenLiteral) || c.isa(Class::TokenInterpolation)
        })
    };
    if ch == b'-' {
        if !treat_as_literal(tok, tok.prior_significant) {
            return made(tok, 1, Class::TokenLiteral);
        }
        let mut tokens: Vec<usize> = tok
            .make_token(1, Class::TokenOperator, &Arg::default())?
            .into_iter()
            .collect();
        tokens.extend(tok.get_token()?);
        if !treat_as_literal(tok, tokens.get(1).copied())
            && let Some(&first) = tokens.first()
        {
            tok.tree.rebless(first, Class::TokenLiteral);
        }
        return Ok(tokens.into_iter().map(Out::Tok).collect());
    }
    Ok(if ch == b'|' {
        vec![Out::Len(1)]
    } else {
        Vec::new()
    })
}

/// `Token::Code::__PPIX_TOKENIZER__regexp`.
fn code(tok: &Tokenizer, ch: u8) -> Vec<Out> {
    if ch != b'{' {
        return Vec::new();
    }
    match tok.find_matching_delimiter() {
        Some(offset) if offset > 0 => vec![Out::Len(offset + 1)],
        _ => Vec::new(),
    }
}

/// `Token::Condition::__PPIX_TOKENIZER__regexp`.
fn condition(tok: &mut Tokenizer) -> Vec<Out> {
    let recognize = [
        (pat!(r"\A\((?:([0-9]+)|R([0-9]+))\)"), false, None),
        (pat!(r"\A\(R\)"), false, Some(b"0".as_slice())),
        (
            pat!(r"\A\((?:<([_A-Za-z]\w*)>|'([_A-Za-z]\w*)'|R&([_A-Za-z]\w*))\)"),
            true,
            None,
        ),
        (pat!(r"\A\(DEFINE\)"), false, Some(b"0".as_slice())),
    ];
    for (re, named, capture) in recognize {
        if let Some(accept) = tok.find_regexp(re).filter(|&n| n > 0) {
            let arg = Arg {
                is_named: Some(named),
                capture,
            };
            return tok
                .make_token(accept, Class::TokenCondition, &arg)
                .ok()
                .flatten()
                .map(Out::Tok)
                .into_iter()
                .collect();
        }
    }
    Vec::new()
}

/// `Token::GroupType`'s tokenizer, with the per-class `__match_setup`.
fn group_type(tok: &mut Tokenizer, class: Class) -> Vec<Out> {
    let delim = tok.delimiter_start;
    let accept = match class {
        Class::TokenGroupTypeModifier => group_modifier(tok, delim),
        Class::TokenGroupTypeNamedCapture => group_named_capture(tok, delim),
        _ => group_defs(tok, class, delim),
    };
    let Some(accept) = accept else {
        return Vec::new();
    };
    match class {
        Class::TokenGroupTypeAssertion => {
            if tok.cookies.lookaround.is_none() {
                tok.cookies.lookaround = Some(1);
            }
        }
        Class::TokenGroupTypeCode => tok.expect(&[Class::TokenCode]),
        Class::TokenGroupTypeSwitch => tok.expect(&[Class::TokenCondition]),
        _ => {}
    }
    vec![Out::Len(accept)]
}

/// The defining strings of the simple group types, sorted as Perl sorts
/// them, with the suffix that must follow.
const fn group_defs_for(class: Class) -> (&'static [&'static str], Option<u8>) {
    match class {
        Class::TokenGroupTypeAssertion => (
            &[
                "*negative_lookahead:",
                "*negative_lookbehind:",
                "*nla:",
                "*nlb:",
                "*pla:",
                "*plb:",
                "*positive_lookahead:",
                "*positive_lookbehind:",
                "?!",
                "?<!",
                "?<=",
                "?=",
            ],
            None,
        ),
        Class::TokenGroupTypeAtomicScriptRun => (&["*asr:", "*atomic_script_run:"], None),
        Class::TokenGroupTypeBranchReset => (&["?|"], None),
        Class::TokenGroupTypeCode => (&["*", "?", "??", "?p"], Some(b'{')),
        Class::TokenGroupTypeScriptRun => (&["*script_run:", "*sr:", "+script_run:"], None),
        Class::TokenGroupTypeSubexpression => (&["*atomic:", "?>"], None),
        Class::TokenGroupTypeSwitch => (&["?"], Some(b'(')),
        _ => (&[], None),
    }
}

/// `__make_group_type_matcher` for the table-driven group types.
fn group_defs(tok: &mut Tokenizer, class: Class, delim: Option<u8>) -> Option<usize> {
    let (defs, suffix) = group_defs_for(class);
    let rem = tok.remainder();
    for def in defs {
        let mut pattern: Vec<u8> = Vec::new();
        for &b in def.as_bytes() {
            if Some(b) == delim {
                pattern.push(b'\\');
            }
            pattern.push(b);
        }
        if rem.starts_with(&pattern) {
            if let Some(s) = suffix
                && rem.get(pattern.len()) != Some(&s)
            {
                continue;
            }
            let matched = rem[..pattern.len()].to_vec();
            let len = pattern.len();
            tok.set_found(&matched, Vec::new());
            return Some(len);
        }
    }
    None
}

/// `Token::GroupType::Modifier::__make_group_type_matcher`.
fn group_modifier(tok: &mut Tokenizer, delim: Option<u8>) -> Option<usize> {
    let pats = match delim {
        Some(b'?') => [pat!(r"\A\\\?[a-z]*-?[a-z]*:"), pat!(r"\A\\\?\^[a-z]*:")],
        Some(b'-') => [pat!(r"\A\?[a-z]*(?:\\-)?[a-z]*:"), pat!(r"\A\?\^[a-z]*:")],
        Some(b':') => [pat!(r"\A\?[a-z]*-?[a-z]*\\:"), pat!(r"\A\?\^[a-z]*\\:")],
        _ => [pat!(r"\A\?[a-z]*-?[a-z]*:"), pat!(r"\A\?\^[a-z]*:")],
    };
    pats.into_iter()
        .find_map(|re| tok.find_regexp(re))
        .filter(|&n| n > 0)
}

/// `Token::GroupType::NamedCapture::__make_group_type_matcher`.
fn group_named_capture(tok: &mut Tokenizer, delim: Option<u8>) -> Option<usize> {
    let pats = match delim {
        Some(b'?') => [
            pat!(r"\A\\\?P?<([_A-Za-z]\w*)>"),
            pat!(r"\A\\\?'([_A-Za-z]\w*)'"),
        ],
        Some(b'\'') => [
            pat!(r"\A\?P?<([_A-Za-z]\w*)>"),
            pat!(r"\A\?\\'([_A-Za-z]\w*)\\'"),
        ],
        _ => [
            pat!(r"\A\?P?<([_A-Za-z]\w*)>"),
            pat!(r"\A\?'([_A-Za-z]\w*)'"),
        ],
    };
    pats.into_iter()
        .find_map(|re| tok.find_regexp(re))
        .filter(|&n| n > 0)
}
