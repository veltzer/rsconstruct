//! The `__PPIX_LEXER__finalize` and `__PPIX_LEXER__record_capture_number`
//! methods: what the lexer does to the finished tree before handing it out.

use super::class::Class;
use super::lexer::Lexer;
use super::tokenizer::parse_number;
use super::tree::NodeId;

impl Lexer {
    /// `__PPIX_LEXER__finalize`: the number of failures in the element.
    pub(super) fn finalize_elem(&mut self, id: NodeId) -> usize {
        let class = self.class(id);
        match class {
            Class::TokenCharClassPosixUnknown => 1,
            c if c.isa(Class::TokenUnknown) => 1,
            c if c.isa(Class::TokenStructure) => {
                self.tok.tree.elems[id].is_quantifier = false;
                0
            }
            c if c.isa(Class::TokenQuantifier) => self.finalize_quantifier_token(id),
            c if c.isa(Class::Token) => 0,
            Class::StructureQuantifier => self.finalize_quantifier_structure(id),
            Class::StructureCode => self.finalize_code(id),
            Class::StructureSwitch => self.finalize_switch(id),
            Class::StructureRegexp => {
                let rslt = self.finalize_elements(id);
                let next = self.record_capture_number(id, 1);
                self.tok.tree.elems[id].max_capture = usize::try_from(next - 1).unwrap_or(0);
                rslt
            }
            _ => self.finalize_elements(id),
        }
    }

    /// `Node::__PPIX_LEXER__finalize`.
    fn finalize_elements(&mut self, id: NodeId) -> usize {
        let mut total = 0;
        for e in self.tok.tree.elements(id) {
            total += self.finalize_elem(e);
        }
        total
    }

    /// `__in_look_behind`: whether an enclosing assertion looks behind.
    fn in_look_behind(&self, id: NodeId) -> bool {
        let tree = &self.tok.tree;
        let mut cur = tree.parent(id);
        while let Some(p) = cur {
            if tree.isa(p, Class::StructureAssertion) && !self.is_look_ahead(p) {
                return true;
            }
            cur = tree.parent(p);
        }
        false
    }

    /// `Structure::Assertion->is_look_ahead`.
    fn is_look_ahead(&self, assertion: NodeId) -> bool {
        let tree = &self.tok.tree;
        let Some(&kind) = tree.elems[assertion].kind.first() else {
            return false;
        };
        let content = &tree.elems[kind].content;
        let mut unescaped = Vec::new();
        let mut i = 0;
        while i < content.len() {
            if content[i] == b'\\' && i + 1 < content.len() {
                i += 1;
            }
            unescaped.push(content[i]);
            i += 1;
        }
        matches!(
            unescaped.as_slice(),
            b"?!" | b"*nla:" | b"*negative_lookahead:" | b"?=" | b"*pla:" | b"*positive_lookahead:"
        )
    }

    /// `Token::Quantifier::__PPIX_LEXER__finalize`.
    fn finalize_quantifier_token(&mut self, id: NodeId) -> usize {
        if self.in_look_behind(id) {
            if self.content(id) == b"?" {
                return 0;
            }
            self.tok.tree.rebless(id, Class::TokenUnknown);
            return 1;
        }
        0
    }

    /// `Structure::Quantifier::__PPIX_LEXER__finalize`.
    fn finalize_quantifier_structure(&mut self, id: NodeId) -> usize {
        if self.in_look_behind(id) {
            let content = self.tok.tree.content(id);
            if content.len() >= 2 && content[0] == b'{' && content[content.len() - 1] == b'}' {
                let quant = &content[1..content.len() - 1];
                if quant.last() == Some(&b',') {
                    return self.too_big(id);
                }
                let mut parts: Vec<&[u8]> = quant.split(|&b| b == b',').collect();
                while parts.last().is_some_and(|p| p.is_empty()) {
                    parts.pop();
                }
                let lo = parts.first().copied();
                let hi = parts.get(1).copied().or(lo);
                for part in [lo, hi].into_iter().flatten() {
                    if !part.is_empty()
                        && part.iter().all(u8::is_ascii_digit)
                        && parse_number(part) >= 256
                    {
                        return self.too_big(id);
                    }
                }
            }
        }
        0
    }

    /// `_too_big`.
    fn too_big(&mut self, id: NodeId) -> usize {
        self.tok.tree.rebless(id, Class::StructureUnknown);
        1
    }

    /// `__error` of any element: rebless to its unknown class.
    fn error(&mut self, id: NodeId) -> usize {
        let class = if self.class(id).isa(Class::Structure) {
            Class::StructureUnknown
        } else if self.class(id).isa(Class::Node) {
            Class::NodeUnknown
        } else {
            Class::TokenUnknown
        };
        self.tok.tree.rebless(id, class);
        1
    }

    /// `Structure::Code::__PPIX_LEXER__finalize`.
    fn finalize_code(&mut self, id: NodeId) -> usize {
        let mut count = 0;
        let mut errors = 0;
        for kid in self.tok.tree.elems[id].children.clone() {
            if self.class(kid).isa(Class::TokenCode) {
                count += 1;
                if count == 1 {
                    continue;
                }
            }
            errors += 1;
            self.error(kid);
        }
        errors
    }

    /// `Structure::Switch::__PPIX_LEXER__finalize`.
    fn finalize_switch(&mut self, id: NodeId) -> usize {
        let mut rslt = 0;
        let alternations: Option<i64> = self.tok.tree.elems[id].children.first().and_then(|&c| {
            let class = self.class(c);
            if class.isa(Class::StructureAssertion)
                || class.isa(Class::StructureCode)
                || class.isa(Class::TokenCondition)
            {
                Some(i64::from(self.tok.tree.content(c) != b"(DEFINE)"))
            } else {
                None
            }
        });
        if let Some(mut alternations) = alternations {
            for kid in self.tok.tree.elems[id].children.clone() {
                if !self.class(kid).isa(Class::TokenOperator) || self.content(kid) != b"|" {
                    continue;
                }
                alternations -= 1;
                if alternations >= 0 {
                    continue;
                }
                self.error(kid);
            }
        } else {
            self.error(id);
            rslt += 1;
        }
        rslt + self.finalize_elements(id)
    }

    /// `__PPIX_LEXER__record_capture_number`: number the captures under the
    /// element, `number` being the next free number; returns the next one.
    fn record_capture_number(&mut self, id: NodeId, number: i64) -> i64 {
        let class = self.class(id);
        let mut number = number;
        if class.isa(Class::TokenReference) {
            if let Some(data) = self.tok.tree.elems[id].reference.as_mut()
                && !data.absolute_exists
                && let Some(n) = data
                    .number
                    .clone()
                    .filter(|n| matches!(n.first(), Some(b'-' | b'+')))
            {
                let mut delta = parse_number(&n);
                if delta > 0 {
                    delta -= 1;
                }
                data.absolute = Some(number + delta);
                data.absolute_exists = true;
            }
            return number;
        }
        if !class.isa(Class::Node) {
            return number;
        }
        match class {
            Class::StructureCharSet | Class::StructureQuantifier => return number,
            Class::StructureBranchReset => {
                let original = number;
                let mut hiwater = number;
                for kid in self.tok.tree.elems[id].children.clone() {
                    if self.class(kid).isa(Class::TokenOperator) && self.content(kid) == b"|" {
                        hiwater = hiwater.max(number);
                        number = original;
                    } else {
                        number = self.record_capture_number(kid, number);
                    }
                }
                return number.max(hiwater);
            }
            c if c.isa(Class::StructureCapture) => {
                self.tok.tree.elems[id].number = usize::try_from(number).ok();
                number += 1;
            }
            _ => {}
        }
        for kid in self.tok.tree.elems[id].children.clone() {
            number = self.record_capture_number(kid, number);
        }
        number
    }
}
