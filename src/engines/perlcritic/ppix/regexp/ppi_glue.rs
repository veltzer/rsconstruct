//! Everything that needs PPI: `PPIx::Regexp::Token::Interpolation`'s
//! `_interpolation` (which asks PPI how much of the pattern is a variable
//! with its subscripts), the postfix dereference recognition, and the check
//! that the code of a `Token::Code` parses.
//!
//! This is the only file of the module that names the PPI port. Inside
//! rsconstruct the next line becomes the path of `engines::perlcritic::ppi`.

use super::super::super::ppi::{self, Class as P, Doc, Id};

/// What `_interpolation` wants made of the text it accepted.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Want {
    /// A `Token::Interpolation`.
    Interpolation,
    /// A `Token::Code`: `@{[ ... ]}`.
    Code,
}

/// `PPI::Document->new(\$source)`, or `None` where it returns undef.
pub fn parse(source: &[u8]) -> Option<Doc> {
    ppi::parse(source, b"").ok()
}

/// Whether PPI can parse the source: `Token::Code->ppi` is undef if not, and
/// `__recognize_postderef` dies on it.
pub fn parses(source: &[u8]) -> bool {
    parse(source).is_some()
}

/// `__recognize_postderef` with an element as the iterator: the length of
/// the postfix dereference `elem` starts, or `None`.
fn postderef(doc: &Doc, elem: Id) -> Option<usize> {
    if !doc.isa(elem, P::Cast) {
        return None;
    }
    let content = doc.content(elem);
    if let Some(stem) = content.strip_suffix(b"*") {
        if matches!(stem, b"$" | b"$#" | b"@") {
            return Some(content.len());
        }
        return None;
    }
    if matches!(content.as_slice(), b"$" | b"$#" | b"@") {
        let next = doc.snext_sibling(elem)?;
        if !doc.isa(next, P::StructureSubscript) {
            return None;
        }
        return Some(content.len() + doc.content(next).len());
    }
    None
}

/// `Token::Interpolation::_square`.
fn square(doc: &Doc, kids: &[Id]) -> bool {
    doc.isa(kids[0], P::Number) || doc.isa(kids[0], P::Symbol)
}

/// `Token::Interpolation::_curly`.
fn curly(doc: &Doc, kids: &[Id]) -> bool {
    if doc.isa(kids[0], P::Word) {
        if kids.len() == 1 {
            return true;
        }
        if doc.isa(kids[1], P::Operator) && doc.content(kids[1]) == b"=>" {
            return true;
        }
    }
    if doc.isa(kids[0], P::Symbol) {
        if kids.len() == 1 {
            return true;
        }
        if kids.len() == 2 && doc.isa(kids[1], P::StructureSubscript) {
            return true;
        }
    }
    false
}

/// `Token::Interpolation::_subscript`.
fn subscript(doc: &Doc, structure: Id) -> bool {
    let Some(start) = doc.elems[structure].start else {
        return false;
    };
    let handler = match doc.content(start).as_slice() {
        b"[" => square,
        b"{" => curly,
        _ => return false,
    };
    let kids = doc.schildren(structure);
    if kids.len() != 1 || !doc.isa(kids[0], P::Statement) {
        return false;
    }
    let kids = doc.schildren(kids[0]);
    if kids.is_empty() {
        return false;
    }
    handler(doc, &kids)
}

/// The part of `_interpolation` after the cheap regexp checks: parse the
/// rest of the pattern with PPI and see how much of it is the variable with
/// its subscripts. Returns the length accepted and what to make of it.
pub fn interpolation(remainder: &[u8], in_regexp: bool) -> Option<(usize, Want)> {
    let doc = parse(remainder)?;
    let stmt = doc.find_first(0, |d, id| Some(d.class(id).is_statement()))?;
    let mut accum: Vec<usize> = Vec::new();
    let mut allow_subscript = false;
    let mut want = Want::Interpolation;
    let mut next = doc.schild(stmt, 0)?;
    if doc.isa(next, P::Symbol) {
        accum.push(doc.content(next).len());
        allow_subscript = true;
    } else if doc.isa(next, P::Cast) {
        let cast = doc.content(next);
        accum.push(cast.len());
        next = doc.next_sibling(next)?;
        if doc.isa(next, P::Symbol) {
            allow_subscript = match cast.as_slice() {
                b"$#" => false,
                b"$" | b"@" => true,
                _ => return None,
            };
            accum.push(doc.content(next).len());
        } else if doc.isa(next, P::StructureBlock) {
            let mut kids = doc.schildren(next);
            if kids.len() == 1 && doc.isa(kids[0], P::Statement) {
                kids = doc.schildren(kids[0]);
                if kids.len() == 1
                    && doc.isa(kids[0], P::StructureConstructor)
                    && doc.elems[kids[0]].start.map(|s| doc.content(s)).as_deref() == Some(b"[")
                {
                    want = Want::Code;
                }
            }
            accum.push(doc.content(next).len());
        } else {
            return None;
        }
    } else if doc.isa(next, P::ArrayIndex) {
        accum.push(doc.content(next).len());
    } else {
        return None;
    }
    loop {
        if !allow_subscript {
            break;
        }
        let Some(n) = doc.snext_sibling(next) else {
            break;
        };
        next = n;
        let mut subscr: Vec<usize> = Vec::new();
        if doc.isa(next, P::Operator) {
            if doc.content(next) != b"->" {
                break;
            }
            subscr.push(2);
            let Some(n) = doc.next_sibling(next) else {
                break;
            };
            next = n;
            if let Some(deref) = postderef(&doc, next) {
                accum.extend(subscr);
                accum.push(deref);
                break;
            }
        }
        if !doc.isa(next, P::StructureSubscript) {
            break;
        }
        if doc.elems[next].finish.is_none() {
            break;
        }
        if in_regexp && !subscript(&doc, next) {
            break;
        }
        accum.extend(subscr);
        accum.push(doc.content(next).len());
    }
    Some((accum.iter().sum(), want))
}
