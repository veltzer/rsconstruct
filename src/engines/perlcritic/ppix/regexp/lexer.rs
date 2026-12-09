//! `PPIx::Regexp::Lexer`: builds the tree from the token stream, and the
//! `__PPIX_LEXER__finalize` pass that counts failures and numbers captures.

use std::collections::{BTreeSet, VecDeque};

use super::class::Class;
use super::tokenizer::{Die, Tokenizer, close_bracket};
use super::tree::NodeId;

/// One level of `_rslt`: the closing string expected and the items so far,
/// the first being the start token (if any).
struct Frame {
    close: Vec<u8>,
    items: Vec<Option<NodeId>>,
}

/// The lexer.
pub struct Lexer {
    /// The tokenizer, and with it the arena.
    pub tok: Tokenizer,
    deferred: VecDeque<NodeId>,
    /// `failures`.
    pub failures: usize,
    rslt: Vec<Frame>,
}

/// The closing string of an opening bracket token's content.
const fn bracket(content: &[u8]) -> Option<&'static [u8]> {
    match content {
        b"{" => Some(b"}"),
        b"(" => Some(b")"),
        b"[" => Some(b"]"),
        b"(?[" => Some(b"])"),
        _ => None,
    }
}

/// `$reclass`: the structure class a group type token's class names.
const fn structure_class(group_type: Class) -> Class {
    match group_type {
        Class::TokenGroupTypeAssertion => Class::StructureAssertion,
        Class::TokenGroupTypeAtomicScriptRun => Class::StructureAtomicScriptRun,
        Class::TokenGroupTypeBranchReset => Class::StructureBranchReset,
        Class::TokenGroupTypeCode => Class::StructureCode,
        Class::TokenGroupTypeModifier => Class::StructureModifier,
        Class::TokenGroupTypeNamedCapture => Class::StructureNamedCapture,
        Class::TokenGroupTypeScriptRun => Class::StructureScriptRun,
        Class::TokenGroupTypeSubexpression => Class::StructureSubexpression,
        Class::TokenGroupTypeSwitch => Class::StructureSwitch,
        _ => Class::Structure,
    }
}

impl Lexer {
    /// `new`.
    pub const fn new(tok: Tokenizer) -> Self {
        Self {
            tok,
            deferred: VecDeque::new(),
            failures: 0,
            rslt: Vec::new(),
        }
    }

    /// `_get_token`.
    fn get_token(&mut self) -> Result<Option<NodeId>, Die> {
        if let Some(t) = self.deferred.pop_front() {
            return Ok(Some(t));
        }
        self.tok.next_token()
    }

    /// `_unget_token`.
    fn unget_token(&mut self, token: NodeId) {
        self.deferred.push_front(token);
    }

    pub(super) fn class(&self, id: NodeId) -> Class {
        self.tok.tree.class(id)
    }

    pub(super) fn content(&self, id: NodeId) -> &[u8] {
        &self.tok.tree.elems[id].content
    }

    fn significant(&self, id: NodeId) -> bool {
        self.class(id).significant()
    }

    /// `lex`: the elements the root holds.
    pub fn lex(&mut self) -> Result<Vec<NodeId>, Die> {
        let mut content: Vec<NodeId> = Vec::new();
        self.failures = 0;
        loop {
            let Some(token) = self.get_token()? else {
                self.finalize(&content);
                return Ok(content);
            };
            if self.class(token).isa(Class::TokenDelimiter) {
                self.unget_token(token);
                break;
            }
            content.push(token);
        }
        let extra = self.tok.extra_parts();
        let part_0 = self.get_delimited(Class::StructureRegexp, true)?;
        content.extend(part_0);
        if extra > 0 {
            while let Some(token) = self.get_token()? {
                if self.significant(token) {
                    self.unget_token(token);
                    break;
                }
                content.push(token);
            }
            let expect_open = part_0
                .and_then(|p| self.tok.tree.elems[p].start.first().copied())
                .and_then(|s| self.content(s).first().copied())
                .and_then(close_bracket)
                .is_some();
            let part_1 = self.get_delimited(Class::StructureReplacement, expect_open)?;
            content.extend(part_1);
        }
        while let Some(token) = self.get_token()? {
            content.push(token);
        }
        self.finalize(&content);
        if let Some(part_0) = part_0.filter(|&p| self.class(p) == Class::StructureRegexp) {
            let max_capture = self.tok.tree.elems[part_0].max_capture;
            let names: BTreeSet<Vec<u8>> = self
                .tok
                .tree
                .find(part_0, Class::StructureNamedCapture)
                .into_iter()
                .map(|c| self.capture_name(c))
                .collect();
            for elem in self.tok.tree.find(part_0, Class::TokenBackreference) {
                self.failures += self.rebless_backreference(elem, &names, max_capture);
            }
        }
        Ok(content)
    }

    /// `Structure::NamedCapture->name`.
    fn capture_name(&self, id: NodeId) -> Vec<u8> {
        self.tok.tree.elems[id]
            .kind
            .first()
            .map_or_default(|&t| self.tok.tree.elems[t].name.clone())
    }

    /// `__PPIX_LEXER__rebless` of `Token::Backreference`.
    fn rebless_backreference(
        &mut self,
        elem: NodeId,
        names: &BTreeSet<Vec<u8>>,
        max_capture: usize,
    ) -> usize {
        let tree = &mut self.tok.tree;
        let Some(data) = tree.elems[elem].reference.clone() else {
            return 0;
        };
        if data.is_named {
            if names.contains(&data.name) {
                return 0;
            }
            tree.rebless(elem, Class::TokenUnknown);
            return 1;
        }
        let absolute = data.absolute.unwrap_or(0);
        if absolute <= 0 {
            tree.rebless(elem, Class::TokenUnknown);
            return 1;
        }
        if usize::try_from(absolute).is_ok_and(|a| a <= max_capture) {
            return 0;
        }
        let content = &tree.elems[elem].content;
        if content.len() >= 3
            && content[0] == b'\\'
            && content[1..].iter().all(|b| (b'0'..=b'7').contains(b))
        {
            tree.rebless(elem, Class::TokenLiteral);
            return 0;
        }
        tree.rebless(elem, Class::TokenUnknown);
        1
    }

    /// `_finalize`.
    fn finalize(&mut self, content: &[NodeId]) {
        for &elem in content {
            self.failures += self.finalize_elem(elem);
        }
    }

    /// `_get_delimited`.
    fn get_delimited(
        &mut self,
        class: Class,
        expect_open_bracket: bool,
    ) -> Result<Option<NodeId>, Die> {
        self.rslt = Vec::new();
        if expect_open_bracket {
            let Some(token) = self.get_token()? else {
                return Ok(None);
            };
            if self.class(token).isa(Class::TokenDelimiter) {
                self.rslt.push(Frame {
                    close: Vec::new(),
                    items: vec![Some(token)],
                });
            } else {
                self.rslt.push(Frame {
                    close: Vec::new(),
                    items: vec![None],
                });
                self.unget_token(token);
            }
        } else {
            self.rslt.push(Frame {
                close: Vec::new(),
                items: vec![None],
            });
        }
        while let Some(token) = self.get_token()? {
            if self.class(token).isa(Class::TokenDelimiter) {
                self.unget_token(token);
                break;
            }
            if self.class(token).isa(Class::TokenStructure) {
                let content = self.content(token).to_vec();
                let top_close = self.rslt.last().map_or_default(|f| f.close.clone());
                if let Some(finish) = bracket(&content) {
                    self.rslt.push(Frame {
                        close: finish.to_vec(),
                        items: vec![Some(token)],
                    });
                } else if content == top_close {
                    self.make_node(Some(token))?;
                } else if content != b")" {
                    self.tok.tree.rebless(token, Class::TokenLiteral);
                    self.push_item(token);
                } else if self.rslt.len() > 1 && self.top_start_is_curly() {
                    self.recover_curly(Some(token))?;
                } else {
                    self.failures += 1;
                    self.tok.tree.rebless(token, Class::TokenUnmatched);
                    self.push_item(token);
                }
            } else {
                self.push_item(token);
            }
            self.make_ranges();
        }
        while self.rslt.len() > 1 {
            if self.top_start_is_curly() {
                self.recover_curly(None)?;
            } else {
                self.failures += 1;
                self.make_node(None)?;
            }
        }
        let Some(frame) = self.rslt.pop() else {
            return Err(Die);
        };
        let mut last = frame.items;
        last.push(self.get_token()?);
        Ok(Some(self.structure_new(class, last)))
    }

    fn push_item(&mut self, id: NodeId) {
        if let Some(f) = self.rslt.last_mut() {
            f.items.push(Some(id));
        }
    }

    /// Whether the open frame was started by `{` (`%unclosed`).
    fn top_start_is_curly(&self) -> bool {
        self.rslt
            .last()
            .and_then(|f| f.items.first().copied().flatten())
            .is_some_and(|s| self.content(s) == b"{")
    }

    /// The `Node::Range` check at the end of the loop body.
    fn make_ranges(&mut self) {
        let Some(frame) = self.rslt.last() else {
            return;
        };
        let len = frame.items.len();
        if len < 3 || frame.close != b"]" {
            return;
        }
        let Some(op) = frame.items[len - 2] else {
            return;
        };
        if self.class(op).isa(Class::TokenOperator) && self.content(op) == b"-" {
            let Some(frame) = self.rslt.last_mut() else {
                return;
            };
            let tokens: Vec<NodeId> = frame
                .items
                .split_off(len - 3)
                .into_iter()
                .flatten()
                .collect();
            let range = self.tok.tree.new_node(Class::NodeRange, tokens);
            self.push_item(range);
        }
    }

    /// `_make_node`.
    fn make_node(&mut self, token: Option<NodeId>) -> Result<(), Die> {
        let Some(frame) = self.rslt.pop() else {
            return Err(Die);
        };
        let mut args = frame.items;
        args.push(token);
        let start_content = args
            .first()
            .copied()
            .flatten()
            .map(|s| self.content(s).to_vec())
            .ok_or(Die)?;
        let nodes: Vec<NodeId> = match start_content.as_slice() {
            b"(" => vec![self.round(args)],
            b"[" => vec![self.structure_new_with(Class::StructureCharSet, args, true)],
            b"{" => self.curly(args),
            b"(?[" => vec![self.structure_new(Class::StructureRegexSet, args)],
            _ => vec![self.structure_new(Class::Structure, args)],
        };
        for n in nodes {
            self.push_item(n);
        }
        Ok(())
    }

    /// `_round`.
    fn round(&mut self, args: Vec<Option<NodeId>>) -> NodeId {
        let in_regex_set = self.rslt.iter().any(|f| f.close == b"])");
        if in_regex_set || self.tok.modifier_is(b"n") {
            return self.structure_new(Class::Structure, args);
        }
        self.structure_new(Class::StructureCapture, args)
    }

    /// `_curly`.
    fn curly(&mut self, args: Vec<Option<NodeId>>) -> Vec<NodeId> {
        let last = args.last().copied().flatten();
        if let Some(last) = last {
            let quantifier = {
                let c = self.class(last);
                c.isa(Class::TokenQuantifier)
                    || (c.isa(Class::TokenStructure) && self.tok.tree.elems[last].is_quantifier)
            };
            if quantifier {
                return vec![self.structure_new(Class::StructureQuantifier, args)];
            }
            let tokens: Vec<NodeId> = args.into_iter().flatten().collect();
            for &i in &[0, tokens.len() - 1] {
                self.tok.tree.rebless(tokens[i], Class::TokenLiteral);
            }
            self.recover_curly_quantifiers(&tokens);
            return tokens;
        }
        vec![self.structure_new(Class::Structure, args)]
    }

    /// `_recover_curly`.
    fn recover_curly(&mut self, token: Option<NodeId>) -> Result<(), Die> {
        let Some(frame) = self.rslt.pop() else {
            return Err(Die);
        };
        let content: Vec<NodeId> = frame.items.into_iter().flatten().collect();
        let bottom_last = self
            .rslt
            .first()
            .and_then(|f| f.items.last().copied())
            .ok_or(Die)?
            .ok_or(Die)?;
        let first = content[0];
        if self.class(bottom_last).isa(Class::TokenAssertion) && self.content(bottom_last) == b"\\b"
        {
            self.tok.tree.rebless(first, Class::TokenUnknown);
        } else {
            self.tok.tree.rebless(first, Class::TokenLiteral);
        }
        self.recover_curly_quantifiers(&content);
        if self.rslt.is_empty() {
            return Err(Die);
        }
        for c in content {
            self.push_item(c);
        }
        if let Some(t) = token {
            self.unget_token(t);
        }
        Ok(())
    }

    /// `_recover_curly_quantifiers`.
    fn recover_curly_quantifiers(&mut self, args: &[NodeId]) {
        let is = |l: &Self, i: usize, c: Class| args.get(i).is_some_and(|&a| l.class(a).isa(c));
        if is(self, 0, Class::TokenLiteral)
            && is(self, 1, Class::TokenUnknown)
            && matches!(self.content(args[1]), b"*" | b"+" | b"?")
        {
            self.tok.tree.rebless(args[1], Class::TokenQuantifier);
            if is(self, 2, Class::TokenUnknown) && matches!(self.content(args[2]), b"?" | b"+") {
                self.tok.tree.rebless(args[2], Class::TokenGreediness);
            }
        }
    }

    /// `Structure->__new`.
    fn structure_new(&mut self, class: Class, args: Vec<Option<NodeId>>) -> NodeId {
        self.structure_new_with(class, args, false)
    }

    /// `Structure->__new`, or `Structure::CharClass->__new` (whose type is
    /// the `^` of a negated class) when `char_class` is set.
    fn structure_new_with(
        &mut self,
        class: Class,
        args: Vec<Option<NodeId>>,
        char_class: bool,
    ) -> NodeId {
        let mut args = args;
        let mut finish: Vec<Option<NodeId>> = Vec::new();
        let mut start: Vec<Option<NodeId>> = Vec::new();
        let mut kind: Vec<Option<NodeId>> = Vec::new();
        if char_class {
            finish.push(args.pop().flatten());
            start.push(if args.is_empty() {
                None
            } else {
                args.remove(0)
            });
            let negated = args.first().copied().flatten().is_some_and(|a| {
                self.class(a).isa(Class::TokenOperator) && self.content(a) == b"^"
            });
            if negated {
                kind.push(args.remove(0));
            }
        } else {
            if let Some(f) = args.pop() {
                finish.push(f);
            }
            if !args.is_empty() {
                start.push(args.remove(0));
            }
            while args
                .first()
                .copied()
                .flatten()
                .is_some_and(|a| !self.significant(a))
            {
                start.push(args.remove(0));
            }
            if args
                .first()
                .copied()
                .flatten()
                .is_some_and(|a| self.class(a).isa(Class::TokenGroupType))
            {
                kind.push(args.remove(0));
                while args
                    .first()
                    .copied()
                    .flatten()
                    .is_some_and(|a| !self.significant(a))
                {
                    kind.push(args.remove(0));
                }
            }
        }
        self.check_for_interpolated_match(&mut kind, &mut args);
        let children: Vec<NodeId> = args.into_iter().flatten().collect();
        let class = match kind.first().copied().flatten() {
            Some(first) if self.class(first).isa(Class::TokenGroupType) => {
                structure_class(self.class(first))
            }
            _ => class,
        };
        let id = self.tok.tree.new_node(class, children);
        let e = &mut self.tok.tree.elems[id];
        e.start = start.into_iter().flatten().collect();
        e.kind = kind.into_iter().flatten().collect();
        e.finish = finish.into_iter().flatten().collect();
        self.tok.tree.adopt(id);
        id
    }

    /// `_check_for_interpolated_match`: `(?$mods:...)` and `(?$mods)`, where
    /// the modifiers are interpolated.
    fn check_for_interpolated_match(
        &mut self,
        kind: &mut Vec<Option<NodeId>>,
        args: &mut Vec<Option<NodeId>>,
    ) {
        let is = |l: &Self, args: &[Option<NodeId>], i: usize, c: Class| {
            args.get(i)
                .copied()
                .flatten()
                .is_some_and(|a| l.class(a).isa(c))
        };
        let has = |l: &Self, args: &[Option<NodeId>], i: usize, text: &[u8]| {
            args.get(i)
                .copied()
                .flatten()
                .is_some_and(|a| l.content(a) == text)
        };
        if !(is(self, args, 0, Class::TokenUnknown)
            && has(self, args, 0, b"?")
            && is(self, args, 1, Class::TokenInterpolation))
        {
            return;
        }
        let mut hiwater = 2;
        let take_insignificant =
            |l: &Self, args: &mut Vec<Option<NodeId>>, kind: &mut Vec<Option<NodeId>>| {
                while args
                    .first()
                    .copied()
                    .flatten()
                    .is_some_and(|a| !l.significant(a))
                {
                    kind.push(args.remove(0));
                }
            };
        if is(self, args, 2, Class::TokenLiteral) && has(self, args, 2, b":") {
            self.rebless_arg(args, 0, Class::TokenGroupTypeModifier);
            self.rebless_arg(args, 2, Class::TokenGroupType);
            kind.extend(args.drain(..3));
            take_insignificant(self, args, kind);
            return;
        }
        if is(self, args, 2, Class::TokenLiteral)
            && has(self, args, 2, b"-")
            && is(self, args, 3, Class::TokenInterpolation)
        {
            hiwater = 4;
            if is(self, args, 4, Class::TokenLiteral) && has(self, args, 4, b":") {
                self.rebless_arg(args, 0, Class::TokenGroupTypeModifier);
                self.rebless_arg(args, 2, Class::TokenGroupType);
                self.rebless_arg(args, 4, Class::TokenGroupType);
                kind.extend(args.drain(..5));
                take_insignificant(self, args, kind);
                return;
            }
        }
        for a in args.iter().skip(hiwater).copied().flatten() {
            if self.significant(a) {
                return;
            }
        }
        self.rebless_arg(args, 0, Class::TokenGroupTypeModifier);
        kind.append(args);
    }

    fn rebless_arg(&mut self, args: &[Option<NodeId>], i: usize, class: Class) {
        if let Some(a) = args.get(i).copied().flatten() {
            self.tok.tree.rebless(a, class);
        }
    }
}
