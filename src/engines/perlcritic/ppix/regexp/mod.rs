//! `PPIx::Regexp` 0.091: the tokens and structures of a Perl regular
//! expression, parsed as the Perl module parses them.
//!
//! The tree is an arena: [`Regexp::root`] is the `PPIx::Regexp` object, every
//! other element a token or a structure, indexed by [`NodeId`]. Source is
//! bytes, read as Perl reads a non-UTF-8 string: each byte a character, with
//! ASCII-only `\w` and `\s`.
//!
//! Where Perl's `PPIx::Regexp->new` dies (`Token::Code` inside `(?[ ])`, or
//! code PPI cannot parse), [`parse`] returns `None`.

macro_rules! pat {
    ($src:expr) => {{
        static P: ::std::sync::LazyLock<::regex::bytes::Regex> =
            ::std::sync::LazyLock::new(|| super::tokenizer::compile($src));
        &P
    }};
}

mod class;
mod finalize;
mod handlers;
mod lexer;
mod modifier;
mod ppi_glue;
mod tokenizer;
mod tree;

pub use class::Class;
pub use tree::NodeId;

use lexer::Lexer;
use modifier::ModHash;
use tokenizer::Tokenizer;
use tree::Tree;

/// A parsed regular expression: `PPIx::Regexp`.
#[derive(Clone, Debug)]
pub struct Regexp {
    tree: Tree,
    root: NodeId,
    failures: usize,
    effective: ModHash,
}

/// `PPIx::Regexp->new($content, default_modifiers => [...])`.
///
/// `content` is the text of a PPI regexp token (`m/.../`, `qr/.../`,
/// `s/.../.../`, `/.../`, `?...?`). `default_modifiers` are the modifiers
/// `use re '/x'` and friends put in force (`/x`, `-/x`). Returns `None`
/// where Perl dies.
#[must_use]
pub fn parse(content: &[u8], default_modifiers: &[Vec<u8>]) -> Option<Regexp> {
    let tokenizer = Tokenizer::new(content, default_modifiers);
    let mut lexer = Lexer::new(tokenizer);
    let nodes = lexer.lex().ok()?;
    let failures = lexer.failures;
    let effective = lexer.tok.effective_modifiers().clone();
    let mut tree = lexer.tok.tree;
    let root = tree.new_node(Class::Regexp, nodes);
    Some(Regexp {
        tree,
        root,
        failures,
        effective,
    })
}

impl Regexp {
    /// The `PPIx::Regexp` object itself.
    #[must_use]
    #[cfg(test)]
    pub const fn root(&self) -> NodeId {
        self.root
    }

    /// `ref $elem`.
    #[must_use]
    pub fn class(&self, id: NodeId) -> Class {
        self.tree.class(id)
    }

    /// `->content`.
    #[must_use]
    pub fn content(&self, id: NodeId) -> Vec<u8> {
        self.tree.content(id)
    }

    /// `->significant`.
    #[must_use]
    pub fn significant(&self, id: NodeId) -> bool {
        self.tree.class(id).significant()
    }

    /// `->children`: a node's children, not the start, type and finish of
    /// a structure. Empty for a token.
    #[must_use]
    pub fn children(&self, id: NodeId) -> Vec<NodeId> {
        self.tree.elems[id].children.clone()
    }

    /// A structure's `start` elements.
    #[must_use]
    #[cfg(test)]
    pub fn start(&self, id: NodeId) -> Vec<NodeId> {
        self.tree.elems[id].start.clone()
    }

    /// A structure's `type` elements.
    #[must_use]
    #[cfg(test)]
    pub fn type_elements(&self, id: NodeId) -> Vec<NodeId> {
        self.tree.elems[id].kind.clone()
    }

    /// A structure's `finish` elements.
    #[must_use]
    #[cfg(test)]
    pub fn finish(&self, id: NodeId) -> Vec<NodeId> {
        self.tree.elems[id].finish.clone()
    }

    /// `->tokens`: the leaves under the element, in order (the element
    /// itself for a token).
    #[must_use]
    pub fn tokens(&self, id: NodeId) -> Vec<NodeId> {
        self.tree.tokens(id)
    }

    /// `$re->find( class )`: every descendant of the root that is of the
    /// class, in document order.
    #[must_use]
    pub fn find(&self, class: Class) -> Vec<NodeId> {
        self.tree.find(self.root, class)
    }

    /// `->failures`: the number of tokens and structures Perl could not
    /// make sense of.
    #[must_use]
    pub const fn failures(&self) -> usize {
        self.failures
    }

    /// `->modifier_asserted( $modifier )` on the root: whether the
    /// modifier is in force for the whole expression (trailing modifiers
    /// and the default modifiers together). A trailing `*` asks for the
    /// modifier at any strength (`x*`: `x` or `xx`). A wild card on a
    /// multi-character modifier is an error in Perl and false here.
    #[must_use]
    pub fn modifier_asserted(&self, modifier: &[u8]) -> bool {
        modifier::asserts(&self.effective, modifier).unwrap_or(false)
    }

    /// `->modifier_asserted( "$letter*" )`: how many times the modifier
    /// letter is asserted (`x` is 1, `xx` is 2, absent is 0).
    #[must_use]
    #[cfg(test)]
    pub fn modifier_count(&self, letter: u8) -> usize {
        usize::try_from(modifier::asserts_count(&self.effective, letter)).unwrap_or(usize::MAX)
    }

    /// `->regular_expression`: the `Structure::Regexp` among the root's
    /// children.
    #[must_use]
    pub fn regular_expression(&self) -> Option<NodeId> {
        self.component(Class::StructureRegexp)
    }

    fn component(&self, class: Class) -> Option<NodeId> {
        self.tree.elems[self.root]
            .children
            .iter()
            .copied()
            .find(|&c| self.tree.isa(c, class))
    }

    /// `->max_capture_number` of the root: `None` where Perl returns
    /// undef (no `Structure::Regexp`).
    #[must_use]
    pub fn try_max_capture_number(&self) -> Option<usize> {
        self.regular_expression()
            .map(|r| self.tree.elems[r].max_capture)
    }

    /// `->max_capture_number`, 0 where Perl returns undef.
    #[must_use]
    pub fn max_capture_number(&self) -> usize {
        self.try_max_capture_number().unwrap_or(0)
    }

    /// `Structure::NamedCapture->name`.
    #[must_use]
    pub fn capture_name(&self, id: NodeId) -> Vec<u8> {
        self.tree.elems[id]
            .kind
            .first()
            .map_or_default(|&t| self.tree.elems[t].name.clone())
    }

    /// `Structure::Capture->number`: set for the captures of the regular
    /// expression, not for those in a replacement.
    #[must_use]
    pub fn capture_number(&self, id: NodeId) -> Option<usize> {
        self.tree.elems[id].number
    }

    /// `Token::Reference->is_named`.
    #[must_use]
    pub fn reference_is_named(&self, id: NodeId) -> bool {
        self.tree.elems[id]
            .reference
            .as_ref()
            .is_some_and(|r| r.is_named)
    }

    /// `Token::Reference->name`.
    #[must_use]
    pub fn reference_name(&self, id: NodeId) -> Vec<u8> {
        self.tree.elems[id]
            .reference
            .as_ref()
            .map_or_default(|r| r.name.clone())
    }

    /// `Token::Reference->absolute` as Perl has it, negative when a
    /// relative reference points before the first group.
    #[must_use]
    pub fn reference_absolute_signed(&self, id: NodeId) -> Option<i64> {
        self.tree.elems[id]
            .reference
            .as_ref()
            .and_then(|r| r.absolute)
    }

    /// `Token::Reference->absolute`: the number of the group referred to
    /// (0 for a recursion into the whole pattern). `None` for a named
    /// reference, for one with no computed number, or a negative one.
    #[must_use]
    pub fn reference_absolute(&self, id: NodeId) -> Option<usize> {
        self.reference_absolute_signed(id)
            .and_then(|a| usize::try_from(a).ok())
    }

    /// `Token::Reference->is_relative`.
    #[must_use]
    #[cfg(test)]
    pub fn reference_is_relative(&self, id: NodeId) -> bool {
        self.tree.elems[id]
            .reference
            .as_ref()
            .and_then(|r| r.number.as_ref())
            .is_some_and(|n| matches!(n.first(), Some(b'-' | b'+')))
            && !self.reference_is_named(id)
    }

    /// The string `Token::Code->ppi` hands to `PPI::Document->new`, without
    /// the `#line` and column padding it adds when the token has a
    /// location: the token's content as its class normalizes it (an
    /// `Interpolation` turns `${name}` into `$name`).
    #[must_use]
    pub fn code_ppi_source(&self, id: NodeId) -> Vec<u8> {
        tokenizer::code_source(&self.tree, id)
    }
}
