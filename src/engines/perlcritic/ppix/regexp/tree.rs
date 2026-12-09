//! The arena of elements the tokenizer and lexer build.

use super::class::Class;

/// An index into the arena.
pub type NodeId = usize;

/// What a reference token (`\1`, `\g{name}`, `(?1)`, `(?(1)...)`) knows: the
/// attributes `PPIx::Regexp::Token::Reference` keeps.
#[derive(Clone, Default, Debug)]
pub struct RefData {
    /// `is_named`.
    pub is_named: bool,
    /// `name`, for a named reference.
    pub name: Vec<u8>,
    /// `number`, as written (a digit string with an optional sign).
    pub number: Option<Vec<u8>>,
    /// `exists $self->{absolute}`: the Perl code tells "not computed yet"
    /// (the key is absent) from "undef" (the key is there).
    pub absolute_exists: bool,
    /// `absolute`.
    pub absolute: Option<i64>,
}

/// One element of the tree: a token, or a node with its children.
#[derive(Clone, Debug)]
pub struct Elem {
    /// The element's class.
    pub class: Class,
    /// A token's content.
    pub content: Vec<u8>,
    /// The parent node.
    pub parent: Option<NodeId>,
    /// A node's children (not the start, type and finish of a structure).
    pub children: Vec<NodeId>,
    /// A structure's start elements.
    pub start: Vec<NodeId>,
    /// A structure's type elements.
    pub kind: Vec<NodeId>,
    /// A structure's finish elements.
    pub finish: Vec<NodeId>,
    /// `{is_quantifier}` of a `Token::Structure`.
    pub is_quantifier: bool,
    /// `{number}` of a capture structure.
    pub number: Option<usize>,
    /// `{max_capture_number}` of `Structure::Regexp`.
    pub max_capture: usize,
    /// `{name}` of a `Token::GroupType::NamedCapture`.
    pub name: Vec<u8>,
    /// A reference token's attributes.
    pub reference: Option<RefData>,
    /// `{__caret_undoes_n}` of a modifier token.
    pub caret_undoes_n: bool,
}

impl Elem {
    /// A fresh element of the class with no content.
    pub const fn new(class: Class, content: Vec<u8>) -> Self {
        Self {
            class,
            content,
            parent: None,
            children: Vec::new(),
            start: Vec::new(),
            kind: Vec::new(),
            finish: Vec::new(),
            is_quantifier: false,
            number: None,
            max_capture: 0,
            name: Vec::new(),
            reference: None,
            caret_undoes_n: false,
        }
    }
}

/// The arena.
#[derive(Clone, Default, Debug)]
pub struct Tree {
    /// Every element, indexed by `NodeId`.
    pub elems: Vec<Elem>,
}

impl Tree {
    /// Add an element and return its id.
    pub fn alloc(&mut self, class: Class, content: Vec<u8>) -> NodeId {
        self.elems.push(Elem::new(class, content));
        self.elems.len() - 1
    }

    /// The class of an element.
    pub fn class(&self, id: NodeId) -> Class {
        self.elems[id].class
    }

    /// `isa`.
    pub fn isa(&self, id: NodeId, class: Class) -> bool {
        self.elems[id].class.isa(class)
    }

    /// `__PPIX_ELEM__rebless`: change the class of an element.
    pub fn rebless(&mut self, id: NodeId, class: Class) {
        self.elems[id].class = class;
    }

    /// `elements`: start, type, children and finish of a structure; the
    /// children of any other node; nothing for a token.
    pub fn elements(&self, id: NodeId) -> Vec<NodeId> {
        let e = &self.elems[id];
        let mut out =
            Vec::with_capacity(e.start.len() + e.kind.len() + e.children.len() + e.finish.len());
        out.extend(&e.start);
        out.extend(&e.kind);
        out.extend(&e.children);
        out.extend(&e.finish);
        out
    }

    /// Whether the element is a node (has elements) rather than a token.
    pub fn is_node(&self, id: NodeId) -> bool {
        self.elems[id].class.isa(Class::Node)
    }

    /// `content`: a token's own, a node's elements joined.
    pub fn content(&self, id: NodeId) -> Vec<u8> {
        let mut out = Vec::new();
        self.append_content(id, &mut out);
        out
    }

    fn append_content(&self, id: NodeId, out: &mut Vec<u8>) {
        if self.is_node(id) {
            for e in self.elements(id) {
                self.append_content(e, out);
            }
        } else {
            out.extend(&self.elems[id].content);
        }
    }

    /// `tokens`: the leaves under the element in order.
    pub fn tokens(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        self.collect_tokens(id, &mut out);
        out
    }

    fn collect_tokens(&self, id: NodeId, out: &mut Vec<NodeId>) {
        if self.is_node(id) {
            for e in self.elements(id) {
                self.collect_tokens(e, out);
            }
        } else {
            out.push(id);
        }
    }

    /// `parent`.
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.elems[id].parent
    }

    /// `find`: every descendant that is of the class, in document order.
    pub fn find(&self, id: NodeId, class: Class) -> Vec<NodeId> {
        let mut out = Vec::new();
        self.find_into(id, class, &mut out);
        out
    }

    fn find_into(&self, id: NodeId, class: Class, out: &mut Vec<NodeId>) {
        for e in self.elements(id) {
            if self.isa(e, class) {
                out.push(e);
            }
            if self.is_node(e) {
                self.find_into(e, class, out);
            }
        }
    }

    /// Set the parent of every element of `node` (start, type, children,
    /// finish) to `node`.
    pub fn adopt(&mut self, node: NodeId) {
        for e in self.elements(node) {
            self.elems[e].parent = Some(node);
        }
    }

    /// `Node::__new`: a node of the class with the children.
    pub fn new_node(&mut self, class: Class, children: Vec<NodeId>) -> NodeId {
        let id = self.alloc(class, Vec::new());
        self.elems[id].children = children;
        self.adopt(id);
        id
    }
}
