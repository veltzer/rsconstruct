//! `PPIx::Regexp::Tokenizer`: the machinery the per-class tokenizers in
//! `handlers` run on (`make_token`, `find_regexp`, the cookies, the modes),
//! and the three modes of its own (`init`, `finish`, and the fallbacks).

use std::collections::VecDeque;
use std::sync::LazyLock;

use regex::bytes::{Regex, RegexBuilder};

use super::class::Class;
use super::modifier::{self, ModHash, ModVal};
use super::ppi_glue;
use super::tree::{NodeId, RefData, Tree};

/// An exception Perl raises mid-parse (`confess`, a method call on a
/// non-object): the whole `PPIx::Regexp->new` dies.
#[derive(Clone, Copy, Debug)]
pub struct Die;

/// The tokenizer's mode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Before the first token.
    Init,
    /// Inside the pattern.
    Regexp,
    /// Inside the replacement of `s///`.
    Repl,
    /// At a closing delimiter.
    Finish,
    /// Done.
    Kaput,
}

/// What a per-class tokenizer returns for one item: a length (a token of the
/// tokenizer's own class) or a token already made.
#[derive(Clone, Copy, Debug)]
pub enum Out {
    /// A token of this many characters of the tokenizer's own class.
    Len(usize),
    /// A token already made.
    Tok(NodeId),
}

/// The state of the `COOKIE_QUANT` closure.
#[derive(Clone, Copy, Debug)]
pub struct QuantCookie {
    /// Commas seen.
    pub commas: u32,
    /// Whether a digit is allowed next.
    pub allow_digit: bool,
}

/// One level of the `COOKIE_QUOTE` stack.
#[derive(Clone, Copy, Debug)]
pub struct QuoteFrame {
    /// Which of `\L \U \F` (1) and `\Q` (2) are in force.
    pub mask: u8,
    /// Whether the `reject` closure makes literals (inside `\Q`).
    pub rejects_literal: bool,
}

/// The tokenizer's cookies.
#[derive(Clone, Default, Debug)]
pub struct Cookies {
    /// `COOKIE_CLASS`.
    pub class: bool,
    /// `COOKIE_REGEX_SET`.
    pub regex_set: bool,
    /// `COOKIE_QUANT`.
    pub quant: Option<QuantCookie>,
    /// `COOKIE_QUOTE`.
    pub quote: Option<Vec<QuoteFrame>>,
    /// `COOKIE_LOOKAROUND_ASSERTION`: the nesting depth.
    pub lookaround: Option<i64>,
}

/// The captures of the last `find_regexp`.
#[derive(Clone, Default, Debug)]
pub struct Found {
    /// `$1` and on.
    pub captures: Vec<Option<Vec<u8>>>,
    /// The whole match.
    pub matched: Vec<u8>,
}

/// Arguments of `make_token`.
#[derive(Clone, Copy, Default, Debug)]
pub struct Arg<'a> {
    /// `is_named` of a reference token.
    pub is_named: Option<bool>,
    /// `capture` of a reference token.
    pub capture: Option<&'a [u8]>,
}

/// A compiled pattern, lazily.
pub type Pat = LazyLock<Regex>;

/// Compile a byte pattern with `/s` and no Unicode.
pub fn compile(src: &str) -> Regex {
    RegexBuilder::new(src)
        .unicode(false)
        .dot_matches_new_line(true)
        .build()
        .unwrap_or_else(|e| panic!("bad built-in pattern {src}: {e}"))
}

/// Perl's `\s` on a byte string.
pub const fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C)
}

/// The bracket `close_bracket` pairs with.
pub const fn close_bracket(b: u8) -> Option<u8> {
    match b {
        b'(' => Some(b')'),
        b'{' => Some(b'}'),
        b'<' => Some(b'>'),
        b'[' => Some(b']'),
        _ => None,
    }
}

/// The tokenizer.
pub struct Tokenizer {
    /// The arena the tokens go in.
    pub tree: Tree,
    /// The string being tokenized.
    pub content: Vec<u8>,
    /// Where the next token starts.
    pub cursor_curr: usize,
    /// Where the part being tokenized ends.
    pub cursor_limit: usize,
    /// Where the trailing modifiers start.
    cursor_modifiers: usize,
    default_modifiers: Vec<Vec<u8>>,
    /// The closing delimiter.
    pub delimiter_finish: Option<u8>,
    /// The opening delimiter.
    pub delimiter_start: Option<u8>,
    /// The current mode.
    pub mode: Mode,
    kind: Vec<u8>,
    /// The modifier stack.
    pub modifiers: Vec<ModHash>,
    /// The cookies.
    pub cookies: Cookies,
    expect: Option<Vec<Class>>,
    expect_next: Option<Vec<Class>>,
    pending: VecDeque<NodeId>,
    /// The most recent significant token.
    pub prior_significant: Option<NodeId>,
    /// What the last `find_regexp` found.
    pub found: Option<Found>,
    effective: ModHash,
    trailing: Vec<NodeId>,
}

/// The classes with tokenizers, in the order of `__tokenizer_classes`.
const TOKENIZER_CLASSES: [Class; 11] = [
    Class::TokenLiteral,
    Class::TokenInterpolation,
    Class::TokenControl,
    Class::TokenCharClassSimple,
    Class::TokenQuantifier,
    Class::TokenGreediness,
    Class::TokenCharClassPosix,
    Class::TokenStructure,
    Class::TokenAssertion,
    Class::TokenBackreference,
    Class::TokenOperator,
];

impl Tokenizer {
    /// `new`.
    pub fn new(content: &[u8], default_modifiers: &[Vec<u8>]) -> Self {
        Self {
            tree: Tree::default(),
            content: content.to_vec(),
            cursor_curr: 0,
            cursor_limit: content.len(),
            cursor_modifiers: 0,
            default_modifiers: default_modifiers.to_vec(),
            delimiter_finish: None,
            delimiter_start: None,
            mode: Mode::Init,
            kind: Vec::new(),
            modifiers: vec![ModHash::new()],
            cookies: Cookies::default(),
            expect: None,
            expect_next: None,
            pending: VecDeque::new(),
            prior_significant: None,
            found: None,
            effective: ModHash::new(),
            trailing: Vec::new(),
        }
    }

    /// `__effective_modifiers`.
    pub const fn effective_modifiers(&self) -> &ModHash {
        &self.effective
    }

    /// `__number_of_extra_parts`: 1 for `s`.
    pub fn extra_parts(&self) -> usize {
        usize::from(self.kind == b"s")
    }

    /// `interpolates`.
    pub fn interpolates(&self) -> bool {
        self.delimiter_start != Some(b'\'')
    }

    /// `peek`.
    pub fn peek(&self, offset: usize) -> Option<u8> {
        let at = offset + self.cursor_curr;
        if at >= self.cursor_limit {
            return None;
        }
        self.content.get(at).copied()
    }

    /// The remainder of the content up to the limit (`_remainder`).
    pub fn remainder(&self) -> &[u8] {
        let end = self.cursor_limit.min(self.content.len());
        let start = self.cursor_curr.min(end);
        &self.content[start..end]
    }

    /// `find_regexp`: match the pattern against the remainder; the length of
    /// the match on success. Every pattern is anchored with `\A`.
    pub fn find_regexp(&mut self, pat: &Pat) -> Option<usize> {
        let caps = pat.captures(self.remainder())?;
        let whole = caps.get(0)?;
        let found = Found {
            captures: caps
                .iter()
                .skip(1)
                .map(|m| m.map(|m| m.as_bytes().to_vec()))
                .collect(),
            matched: whole.as_bytes().to_vec(),
        };
        let end = whole.end();
        self.found = Some(found);
        Some(end)
    }

    /// Record the result of a hand-written match as `find_regexp` would.
    pub fn set_found(&mut self, matched: &[u8], captures: Vec<Option<Vec<u8>>>) {
        self.found = Some(Found {
            captures,
            matched: matched.to_vec(),
        });
    }

    /// `match`.
    pub fn matched(&self) -> &[u8] {
        self.found.as_ref().map_or(&[], |f| f.matched.as_slice())
    }

    /// `find_matching_delimiter`.
    pub fn find_matching_delimiter(&self) -> Option<usize> {
        let start = *self.content.get(self.cursor_curr)?;
        let bracket = close_bracket(start);
        let finish = bracket.unwrap_or(start);
        let mut nest: i64 = 0;
        let mut inx = self.cursor_curr;
        loop {
            inx += 1;
            if inx >= self.cursor_limit {
                return None;
            }
            let ch = *self.content.get(inx)?;
            if ch == b'\\' && finish != b'\\' {
                inx += 1;
            } else if bracket.is_some() && ch == start {
                nest += 1;
            } else if ch == finish {
                nest -= 1;
                if nest < 0 {
                    return Some(inx - self.cursor_curr);
                }
            }
        }
    }

    /// `modifier` with a wild card: the count of a one-letter modifier in
    /// the current scope.
    pub fn modifier_count(&self, letter: u8) -> u64 {
        self.modifiers
            .last()
            .map_or(0, |m| modifier::asserts_count(m, letter))
    }

    /// `modifier` of two letters (`xx`).
    pub fn modifier_is(&self, name: &[u8]) -> bool {
        self.modifiers
            .last()
            .and_then(|m| modifier::asserts(m, name))
            .unwrap_or(false)
    }

    /// `modifier_duplicate`.
    pub fn modifier_duplicate(&mut self) {
        if let Some(top) = self.modifiers.last().cloned() {
            self.modifiers.push(top);
        }
    }

    /// `modifier_modify`.
    pub fn modifier_modify(&mut self, args: &ModHash) {
        if let Some(top) = self.modifiers.last_mut() {
            *top = modifier::modify(top, args);
        }
    }

    /// `modifier_pop`: never pops the last scope.
    pub fn modifier_pop(&mut self) {
        if self.modifiers.len() > 1 {
            self.modifiers.pop();
        }
    }

    /// `modifier_seen`.
    pub fn modifier_seen(&self, letter: u8) -> bool {
        self.modifiers
            .iter()
            .any(|m| m.contains_key([letter].as_slice()))
    }

    /// `expect`.
    pub fn expect(&mut self, classes: &[Class]) {
        if classes.is_empty() {
            return;
        }
        self.expect_next = Some(classes.to_vec());
        self.expect = None;
    }

    /// `set_mode`.
    fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        if mode == Mode::Kaput {
            self.cursor_curr = self.content.len();
            self.cursor_limit = self.content.len();
        }
    }

    /// `make_token`: the token of `length` characters at the cursor, or
    /// `None` where there is nothing left to make one of.
    pub fn make_token(
        &mut self,
        length: usize,
        class: Class,
        arg: &Arg,
    ) -> Result<Option<NodeId>, Die> {
        let mut length = length;
        if length + self.cursor_curr > self.cursor_limit {
            length = self.cursor_limit.saturating_sub(self.cursor_curr);
            if length == 0 {
                return Ok(None);
            }
        }
        let end = (self.cursor_curr + length).min(self.content.len());
        let start = self.cursor_curr.min(end);
        let content = self.content[start..end].to_vec();
        let id = self.tree.alloc(class, content);
        self.new_token(id, class, arg)?;
        if class.significant() {
            self.expect = None;
        }
        self.cursor_curr += length;
        self.found = None;
        self.run_cookies(id);
        if class.significant() {
            self.prior_significant = Some(id);
        }
        Ok(Some(id))
    }

    /// The `__new` of the token classes that do more than store content.
    fn new_token(&mut self, id: NodeId, class: Class, arg: &Arg) -> Result<(), Die> {
        if class.isa(Class::TokenModifier) {
            let content = self.tree.elems[id].content.clone();
            let skip = content
                .iter()
                .take_while(|&&b| matches!(b, b'?' | b'/' | b'('))
                .count();
            if content.get(skip) == Some(&b'^') && self.modifier_seen(b'n') {
                self.tree.elems[id].caret_undoes_n = true;
            }
            let mods = self.token_modifiers(id);
            self.modifier_modify(&mods);
        } else if class.isa(Class::TokenReference) {
            self.new_reference(id, arg);
        } else if class == Class::TokenGroupTypeNamedCapture {
            let name = self
                .found
                .as_ref()
                .and_then(|f| f.captures.iter().flatten().next().cloned())
                .ok_or(Die)?;
            self.tree.elems[id].name = name;
        } else if class.isa(Class::TokenCode) {
            if self.cookies.regex_set && class != Class::TokenInterpolation {
                // `__error` returns 1 from `__new`: `make_token` then calls
                // a method on the number 1.
                return Err(Die);
            }
            let source = self.code_source(id);
            if !ppi_glue::parses(&source) {
                return Err(Die);
            }
        }
        Ok(())
    }

    /// `Token::Modifier->modifiers`: the token's own modifiers, as given to
    /// `modifier_modify`.
    pub fn token_modifiers(&self, id: NodeId) -> ModHash {
        let e = &self.tree.elems[id];
        let mut mods = modifier::aggregate_modifiers(std::slice::from_ref(&e.content));
        if e.caret_undoes_n {
            mods.insert(b"n".to_vec(), ModVal::Num(0));
        }
        if mods.get(b"match_semantics".as_slice()) == Some(&ModVal::Undef) {
            mods.remove(b"match_semantics".as_slice());
        }
        mods
    }

    /// The text `Token::Code->ppi` gives PPI, without the `#line` padding.
    fn code_source(&self, id: NodeId) -> Vec<u8> {
        code_source(&self.tree, id)
    }

    /// `Token::Reference::__new`.
    fn new_reference(&mut self, id: NodeId, arg: &Arg) {
        let capture: Vec<u8> = arg.capture.map_or_else(
            || {
                self.found
                    .as_ref()
                    .and_then(|f| f.captures.iter().flatten().next().cloned())
                    .unwrap_or_default()
            },
            <[u8]>::to_vec,
        );
        let mut data = RefData {
            is_named: arg.is_named.unwrap_or(false),
            ..RefData::default()
        };
        if data.is_named {
            data.absolute_exists = true;
            data.name = capture;
        } else if capture.first().is_some_and(|&b| b == b'-' || b == b'+') {
            data.number = Some(capture);
        } else {
            data.absolute_exists = true;
            data.absolute = Some(parse_number(&capture));
            data.number = Some(capture);
        }
        self.tree.elems[id].reference = Some(data);
    }

    /// Call every cookie with the token just made.
    fn run_cookies(&mut self, id: NodeId) {
        let class = self.tree.class(id);
        if let Some(q) = self.cookies.quant {
            let keep = self.quant_cookie(q, id, class);
            self.cookies.quant = keep;
        }
        if let Some(depth) = self.cookies.lookaround {
            let mut depth = depth;
            if class.isa(Class::TokenStructure) {
                match self.tree.elems[id].content.as_slice() {
                    b"(" => depth += 1,
                    b")" => depth -= 1,
                    _ => {}
                }
            }
            self.cookies.lookaround = if depth == 0 { None } else { Some(depth) };
        }
    }

    /// The `COOKIE_QUANT` closure.
    fn quant_cookie(&self, q: QuantCookie, id: NodeId, class: Class) -> Option<QuantCookie> {
        let mut q = q;
        if class.isa(Class::TokenLiteral) {
            let content = &self.tree.elems[id].content;
            if content.len() == 1 && is_space(content[0]) {
                q.allow_digit = self
                    .prior_significant
                    .is_some_and(|p| matches!(self.tree.elems[p].content.as_slice(), b"{" | b","));
                return Some(q);
            }
            if content.as_slice() == b"," {
                let first = q.commas == 0;
                q.commas += 1;
                return if first { Some(q) } else { None };
            }
            if !q.allow_digit {
                return None;
            }
            return (content.len() == 1 && content[0].is_ascii_digit()).then_some(q);
        }
        class.isa(Class::TokenInterpolation).then_some(q)
    }

    /// `can_be_quantified` of the most recent significant token.
    pub fn prior_can_be_quantified(&self) -> bool {
        let Some(p) = self.prior_significant else {
            return false;
        };
        let class = self.tree.class(p);
        if class.isa(Class::TokenStructure) {
            return matches!(self.tree.elems[p].content.as_slice(), b")" | b"]");
        }
        !(class.isa(Class::TokenQuantifier)
            || class.isa(Class::TokenGreediness)
            || class.isa(Class::TokenNoOp)
            || class == Class::TokenComment
            || class.isa(Class::TokenUnknown)
            || class.isa(Class::TokenGroupType)
            || class.isa(Class::TokenModifier)
            || class.isa(Class::TokenBacktrack))
    }

    /// `is_quantifier` of the most recent significant token.
    pub fn prior_is_quantifier(&self) -> bool {
        let Some(p) = self.prior_significant else {
            return false;
        };
        let class = self.tree.class(p);
        class.isa(Class::TokenQuantifier)
            || (class.isa(Class::TokenStructure) && self.tree.elems[p].is_quantifier)
    }

    /// `_known_tokenizers`: the classes to try at the next character.
    fn known_tokenizers(&mut self) -> Vec<Class> {
        if let Some(next) = self.expect_next.take() {
            self.expect = Some(next);
        }
        let mut out: Vec<Class> = self
            .expect
            .iter()
            .flatten()
            .copied()
            .filter(|&c| super::handlers::can_handle(c, self.mode))
            .collect();
        out.extend(
            TOKENIZER_CLASSES
                .iter()
                .copied()
                .filter(|&c| super::handlers::can_handle(c, self.mode)),
        );
        out
    }

    /// `get_token`: the tokens the next character starts.
    pub fn get_token(&mut self) -> Result<Vec<NodeId>, Die> {
        let ch = self.content.get(self.cursor_curr).copied().unwrap_or(0);
        match self.mode {
            Mode::Init => self.tokenize_init(),
            Mode::Regexp | Mode::Repl => self.tokenize_regexp(ch),
            Mode::Finish => self.tokenize_finish(),
            Mode::Kaput => Err(Die),
        }
    }

    /// `__PPIX_TOKENIZER__regexp` (and its `repl` alias).
    fn tokenize_regexp(&mut self, ch: u8) -> Result<Vec<NodeId>, Die> {
        let mode = self.mode;
        for class in self.known_tokenizers() {
            let outs = super::handlers::run(self, class, ch)?;
            if !outs.is_empty() {
                let mut tokens = Vec::new();
                for out in outs {
                    match out {
                        Out::Tok(t) => tokens.push(t),
                        Out::Len(n) => tokens.extend(self.make_token(n, class, &Arg::default())?),
                    }
                }
                return Ok(tokens);
            }
        }
        let token = if mode == Mode::Repl {
            self.fallback_repl(ch)?
        } else {
            self.fallback_regexp(ch)?
        };
        Ok(token.into_iter().collect())
    }

    /// `__PPIX_TOKEN_FALLBACK__regexp`.
    fn fallback_regexp(&mut self, ch: u8) -> Result<Option<NodeId>, Die> {
        if ch == b'\\' && self.cursor_limit.saturating_sub(self.cursor_curr) > 1 {
            return self.make_token(2, Class::TokenLiteral, &Arg::default());
        }
        self.make_token(1, Class::TokenUnknown, &Arg::default())
    }

    /// `__PPIX_TOKEN_FALLBACK__repl`.
    fn fallback_repl(&mut self, ch: u8) -> Result<Option<NodeId>, Die> {
        if ch == b'\\'
            && let Some(next) = self.peek(1)
        {
            if self.interpolates() || next == b'\'' || next == b'\\' {
                return self.make_token(2, Class::TokenLiteral, &Arg::default());
            }
            return self.make_token(1, Class::TokenLiteral, &Arg::default());
        }
        self.make_token(1, Class::TokenLiteral, &Arg::default())
    }

    /// `next_token`.
    pub fn next_token(&mut self) -> Result<Option<NodeId>, Die> {
        loop {
            if let Some(t) = self.pending.pop_front() {
                return Ok(Some(t));
            }
            if self.cursor_curr >= self.cursor_limit {
                if self.cursor_limit >= self.content.len() || self.mode == Mode::Finish {
                    return Ok(None);
                }
                self.set_mode(Mode::Finish);
                self.cursor_limit += usize::from(self.delimiter_finish.is_some());
            }
            let tokens = self.get_token()?;
            if tokens.is_empty() {
                return Ok(None);
            }
            self.pending.extend(tokens);
        }
    }

    /// `__init_error`.
    fn init_error(&mut self) -> Result<Vec<NodeId>, Die> {
        let len = self.content.len();
        let token = self.make_token(len, Class::TokenUnknown, &Arg::default())?;
        self.set_mode(Mode::Kaput);
        Ok(token.into_iter().collect())
    }

    /// `__PPIX_TOKENIZER__init`.
    fn tokenize_init(&mut self) -> Result<Vec<NodeId>, Die> {
        let content = self.content.clone();
        let Some((leading, kind, next_white, delim_start)) = init_match(&content) else {
            return self.init_error();
        };
        let delim_char = content[delim_start];
        if kind.is_empty() && !matches!(delim_char, b'/' | b'?') {
            return self.init_error();
        }
        if !kind.is_empty() && next_white == 0 && is_word(delim_char) {
            return self.init_error();
        }
        self.kind = kind.to_vec();
        let mut tokens = Vec::new();
        let ws = Arg::default();
        if leading > 0 {
            tokens.extend(self.make_token(leading, Class::TokenWhitespace, &ws)?);
        }
        tokens.extend(self.make_token(kind.len(), Class::TokenStructure, &ws)?);
        if next_white > 0 {
            tokens.extend(self.make_token(next_white, Class::TokenWhitespace, &ws)?);
        }
        self.delimiter_start = Some(delim_char);
        let Some(offset) = self.find_matching_delimiter().filter(|&o| o > 0) else {
            self.cursor_curr = 0;
            let len = self.content.len();
            let token = self.make_token(len, Class::TokenUnknown, &ws)?;
            self.set_mode(Mode::Kaput);
            return Ok(token.into_iter().collect());
        };
        let cursor_limit = self.cursor_curr + offset;
        if self.extra_parts() > 0 {
            let mut pos;
            if close_bracket(delim_char).is_some() {
                pos = self.cursor_curr + offset + 1;
                while let Some(end) = comment_after_space(&content, pos) {
                    pos = end;
                }
                while content.get(pos).is_some_and(|&b| is_space(b)) {
                    pos += 1;
                }
            } else {
                pos = self.cursor_curr + offset;
            }
            let saved_curr = self.cursor_curr;
            let saved_start = self.delimiter_start;
            self.cursor_curr = pos;
            self.delimiter_start = content.get(pos).copied();
            if let Some(s_off) = self.find_matching_delimiter().filter(|&o| o > 0) {
                self.cursor_modifiers = self.cursor_curr + s_off + 1;
                self.cursor_curr = saved_curr;
                self.delimiter_start = saved_start;
            } else {
                self.cursor_curr = 0;
                return self.init_error();
            }
        } else {
            self.cursor_modifiers = cursor_limit + 1;
        }
        self.cursor_limit = cursor_limit;
        self.tokenize_trailing()?;
        self.delimiter_finish = self.content.get(self.cursor_limit).copied();
        tokens.extend(self.make_token(1, Class::TokenDelimiter, &ws)?);
        self.set_mode(Mode::Regexp);
        self.found = None;
        Ok(tokens)
    }

    /// The trailing modifiers, whitespace and junk of `init`.
    fn tokenize_trailing(&mut self) -> Result<(), Die> {
        let saved_curr = self.cursor_curr;
        let saved_limit = self.cursor_limit;
        self.cursor_curr = self.cursor_modifiers;
        self.cursor_limit = self.content.len();
        let mut trailing = Vec::new();
        let len = self.find_regexp(pat!(r"\A[a-z]*")).unwrap_or(0);
        let first = self.make_token(len, Class::TokenModifier, &Arg::default())?;
        trailing.extend(first);
        if let Some(len) = self.find_regexp(pat!(r"\A\s+")).filter(|&l| l > 0) {
            trailing.extend(self.make_token(len, Class::TokenWhitespace, &Arg::default())?);
        }
        if let Some(len) = self.find_regexp(pat!(r"\A.+")).filter(|&l| l > 0) {
            trailing.extend(self.make_token(len, Class::TokenUnknown, &Arg::default())?);
        }
        let mut mods = self.default_modifiers.clone();
        mods.push(first.map_or_else(Vec::new, |t| self.tree.elems[t].content.clone()));
        self.effective = modifier::aggregate_modifiers(&mods);
        self.modifiers = vec![self.effective.clone()];
        self.trailing = trailing;
        self.cursor_curr = saved_curr;
        self.cursor_limit = saved_limit;
        Ok(())
    }

    /// `__PPIX_TOKENIZER__finish`.
    fn tokenize_finish(&mut self) -> Result<Vec<NodeId>, Die> {
        let mut tokens = Vec::new();
        let arg = Arg::default();
        let finish_len = usize::from(self.delimiter_finish.is_some());
        tokens.extend(self.make_token(finish_len, Class::TokenDelimiter, &arg)?);
        if self.cursor_curr == self.cursor_modifiers {
            tokens.append(&mut self.trailing_tokens());
            self.set_mode(Mode::Kaput);
            return Ok(tokens);
        }
        self.cookies = Cookies::default();
        self.cursor_limit = self.cursor_modifiers - 1;
        if self.delimiter_start.and_then(close_bracket).is_some() {
            while self.find_regexp(pat!(r"\A(\s*\n\s*)(#[^\n]*\n)")).is_some() {
                let (white, comment) = {
                    let caps = &self.found.as_ref().ok_or(Die)?.captures;
                    (
                        caps[0].as_ref().map_or(0, Vec::len),
                        caps[1].as_ref().map_or(0, Vec::len),
                    )
                };
                tokens.extend(self.make_token(white, Class::TokenWhitespace, &arg)?);
                tokens.extend(self.make_token(comment, Class::TokenComment, &arg)?);
            }
            if let Some(accept) = self.find_regexp(pat!(r"\A\s+")) {
                tokens.extend(self.make_token(accept, Class::TokenWhitespace, &arg)?);
            }
            self.delimiter_start = self.peek(0);
            tokens.extend(self.make_token(1, Class::TokenDelimiter, &arg)?);
            self.delimiter_finish = self.content.get(self.cursor_limit.wrapping_sub(1)).copied();
        }
        if self.modifier_count(b'e') > 0 {
            let len = self.cursor_limit - self.cursor_curr;
            tokens.extend(self.make_token(len, Class::TokenCode, &arg)?);
            self.cursor_limit = self.content.len();
            tokens.extend(self.make_token(1, Class::TokenDelimiter, &arg)?);
            tokens.append(&mut self.trailing_tokens());
            self.set_mode(Mode::Kaput);
        } else {
            self.set_mode(Mode::Repl);
        }
        Ok(tokens)
    }

    /// `_get_trailing_tokens`.
    fn trailing_tokens(&mut self) -> Vec<NodeId> {
        std::mem::take(&mut self.trailing)
    }
}

/// Perl's `\w` on a byte.
pub const fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// A digit string as the number Perl would make of it (saturating).
pub fn parse_number(s: &[u8]) -> i64 {
    let (neg, digits) = match s.split_first() {
        Some((b'-', rest)) => (true, rest),
        Some((b'+', rest)) => (false, rest),
        _ => (false, s),
    };
    let mut n: i64 = 0;
    for &d in digits {
        if !d.is_ascii_digit() {
            break;
        }
        n = n.saturating_mul(10).saturating_add(i64::from(d - b'0'));
    }
    if neg { -n } else { n }
}

/// The first match of `\A ( \s* ) ( qr | m | s )? ( \s* ) ( . )` with
/// regexp backtracking: the length of the leading space, the type, the
/// length of the space after it, and the index of the delimiter.
fn init_match(content: &[u8]) -> Option<(usize, &[u8], usize, usize)> {
    let white_at = |from: usize| {
        content[from.min(content.len())..]
            .iter()
            .take_while(|&&b| is_space(b))
            .count()
    };
    let max_leading = white_at(0);
    for leading in (0..=max_leading).rev() {
        let at = leading;
        let rest = &content[at..];
        let mut kinds: Vec<&[u8]> = Vec::new();
        for k in [b"qr".as_slice(), b"m", b"s"] {
            if rest.starts_with(k) {
                kinds.push(k);
                break;
            }
        }
        kinds.push(b"");
        for kind in kinds {
            let after = at + kind.len();
            let max_next = white_at(after);
            for next_white in (0..=max_next).rev() {
                let delim = after + next_white;
                if delim < content.len() {
                    return Some((leading, kind, next_white, delim));
                }
            }
        }
    }
    None
}

/// One step of `m/ \G \s* \n \s* \# [^\n]* /smxgc`: where it ends, if the
/// text at `pos` is whitespace with a newline in it and then a comment.
fn comment_after_space(content: &[u8], pos: usize) -> Option<usize> {
    let run = content[pos.min(content.len())..]
        .iter()
        .take_while(|&&b| is_space(b))
        .count();
    let end = pos + run;
    if !content[pos.min(content.len())..end].contains(&b'\n') || content.get(end) != Some(&b'#') {
        return None;
    }
    let line = content[end..].iter().take_while(|&&b| b != b'\n').count();
    Some(end + line)
}

/// `Token::Code::ppi`'s text before PPI sees it (no `#line` padding):
/// the content, normalized by `Token::Interpolation` for its own class.
pub fn code_source(tree: &Tree, id: NodeId) -> Vec<u8> {
    let content = &tree.elems[id].content;
    if tree.class(id) != Class::TokenInterpolation {
        return content.clone();
    }
    normalize_interpolation(content)
}

/// `Token::Interpolation::__ppi_normalize_content`: `${name}` becomes
/// `$name`.
fn normalize_interpolation(content: &[u8]) -> Vec<u8> {
    // The Perl pattern says `^?` where it means `\^?`; with `/m` that is an
    // optional anchor, which matches nothing, so no caret is accepted.
    let caps = pat!(
        r"\A(\$#\$*|[@$]\$*)\{\s*(?:::)*'?((?:\w+(?:(?:::|')\w+)*(?:::)?|[[:punct:]]))\s*\}\z"
    )
    .captures(content);
    caps.map_or_else(
        || content.to_vec(),
        |c| {
            let mut out = c.get(1).map_or_else(Vec::new, |m| m.as_bytes().to_vec());
            out.extend(c.get(2).map_or(&[][..], |m| m.as_bytes()));
            out
        },
    )
}
