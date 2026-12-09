//! The five policies of severity 3 that read regular expressions and
//! interpolating strings with `PPIx::Regexp` and `PPIx::QuoteLike`, and the
//! `Perl::Critic::Document` and `PPIx::QuoteLike::Utils` code they share.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, LazyLock};

use regex::bytes::Regex;

use super::document::CriticDoc;
use super::policies::{
    Explanation, Found, Policy, Settings, found, is_scope, our_variables, symbol_name,
};
use super::ppi::{self, Class, DOCUMENT, Doc, Id};
use super::ppix::quotelike;
use super::ppix::regexp::{self, Regexp};
use super::utils::{
    Fatal, Node, is_function_call, is_method_call, precedence_of, split_nodes_on_comma,
};

/// The settings of the five policies.
#[derive(Clone, Debug)]
pub struct Regexps {
    /// `RequireExtendedFormatting`'s `minimum_regex_length_to_complain_about`.
    pub minimum_regex_length: usize,
    /// `RequireExtendedFormatting`'s `strict`.
    pub strict: bool,
    /// `ProhibitComplexRegexes`'s `max_characters`.
    pub max_characters: usize,
    /// `ProhibitUnusedPrivateSubroutines`'s `private_name_regex`, as
    /// `\A(?:...)\z`.
    pub private_name: Option<Regex>,
    /// Its `allow_name_regex`, the same way; `None` when empty.
    pub allow_name: Option<Regex>,
    /// Its `allow`.
    pub allow: HashSet<Vec<u8>>,
    /// Its `skip_when_using`.
    pub skip_when_using: Vec<Vec<u8>>,
}

impl Default for Regexps {
    fn default() -> Self {
        Self {
            minimum_regex_length: 0,
            strict: false,
            max_characters: 60,
            private_name: None,
            allow_name: None,
            allow: HashSet::new(),
            skip_when_using: Vec::new(),
        }
    }
}

/// `violates` for the five policies.
pub fn violates(
    policy: Policy,
    settings: &Settings,
    critic: &CriticDoc,
    elem: Id,
) -> Result<Vec<Found>, Fatal> {
    let regexps = &settings.harsh.regexps;
    Ok(match policy {
        Policy::RequireExtendedFormatting => require_extended_formatting(regexps, critic, elem)?,
        Policy::ProhibitComplexRegexes => prohibit_complex_regexes(regexps, critic, elem)?,
        Policy::ProhibitUnusedCapture => prohibit_unused_capture(critic, elem)?,
        Policy::ProhibitUnusedVariables => prohibit_unused_variables(critic)?,
        Policy::ProhibitUnusedPrivateSubroutines => {
            prohibit_unused_private_subroutines(regexps, critic, elem)?
        }
        _ => unreachable!("{} does not read regular expressions", policy.short_name()),
    })
}

/// `short_name` for the five policies.
pub const fn short_name(policy: Policy) -> &'static str {
    match policy {
        Policy::RequireExtendedFormatting => "RegularExpressions::RequireExtendedFormatting",
        Policy::ProhibitComplexRegexes => "RegularExpressions::ProhibitComplexRegexes",
        Policy::ProhibitUnusedCapture => "RegularExpressions::ProhibitUnusedCapture",
        Policy::ProhibitUnusedVariables => "Variables::ProhibitUnusedVariables",
        Policy::ProhibitUnusedPrivateSubroutines => "Subroutines::ProhibitUnusedPrivateSubroutines",
        _ => "",
    }
}

/// `applies_to` for the five policies (the first class; `elements` adds
/// the others).
pub const fn applies_to(policy: Policy) -> Class {
    match policy {
        Policy::ProhibitUnusedVariables => Class::Document,
        Policy::ProhibitUnusedPrivateSubroutines => Class::StatementSub,
        _ => Class::RegexpMatch,
    }
}

/// The classes beyond the first that a policy applies to.
pub const fn more_classes(policy: Policy) -> &'static [Class] {
    match policy {
        Policy::RequireExtendedFormatting | Policy::ProhibitComplexRegexes => {
            &[Class::RegexpSubstitute, Class::QuoteLikeRegexp]
        }
        Policy::ProhibitUnusedCapture => &[Class::RegexpSubstitute],
        _ => &[],
    }
}

/// `$EXPL` of the five policies.
pub const fn explanation(policy: Policy) -> Explanation {
    match policy {
        Policy::RequireExtendedFormatting => Explanation::Pages(&[236]),
        Policy::ProhibitComplexRegexes => Explanation::Pages(&[261]),
        Policy::ProhibitUnusedCapture => Explanation::Pages(&[252]),
        Policy::ProhibitUnusedVariables => {
            Explanation::Text("Unused variables clutter code and make it harder to read")
        }
        Policy::ProhibitUnusedPrivateSubroutines => Explanation::Text("Eliminate dead code"),
        _ => Explanation::Text(""),
    }
}

/// `supported_parameters` of the five policies.
pub const fn parameters(policy: Policy) -> &'static [&'static str] {
    match policy {
        Policy::RequireExtendedFormatting => &["minimum_regex_length_to_complain_about", "strict"],
        Policy::ProhibitComplexRegexes => &["max_characters"],
        Policy::ProhibitUnusedPrivateSubroutines => &[
            "private_name_regex",
            "allow",
            "skip_when_using",
            "allow_name_regex",
        ],
        _ => &[],
    }
}

// ---- Perl::Critic::Document.

/// `ppix_regexp_from_element`: the element parsed with the `use re`
/// modifiers in scope, once per element.
pub fn regexp_of(critic: &CriticDoc, elem: Id) -> Result<Arc<Regexp>, Fatal> {
    critic
        .ppix_regexp(elem, || {
            let modifiers = use_re_modifiers(critic, elem);
            regexp::parse(&critic.doc.content(elem), &modifiers).map(Arc::new)
        })
        .ok_or_else(regexp_died)
}

/// What a policy reports where `PPIx::Regexp->new` dies.
fn regexp_died() -> Fatal {
    "PPIx::Regexp could not parse the regular expression".to_string()
}

/// `_find_use_re_modifiers_in_scope_from_element`.
fn use_re_modifiers(critic: &CriticDoc, elem: Id) -> Vec<Vec<u8>> {
    let doc = &critic.doc;
    let mut found = Vec::new();
    for &use_re in critic.find(Class::StatementInclude) {
        if doc.include_module(use_re) != b"re"
            || !element_is_in_lexical_scope_after_statement_containing(doc, elem, use_re)
        {
            continue;
        }
        let prefix: &[u8] = if doc.include_type(use_re).as_deref() == Some(b"no") {
            b"-"
        } else {
            b""
        };
        for child in doc.schildren(use_re) {
            let values = if doc.isa(child, Class::Quote) {
                vec![doc.quote_string(child)]
            } else if doc.isa(child, Class::QuoteLikeWords) {
                doc.words_literal(child)
            } else {
                vec![doc.content(child)]
            };
            for value in values.into_iter().filter(|v| v.first() == Some(&b'/')) {
                found.push([prefix, &value].concat());
            }
        }
    }
    found
}

/// `element_is_in_lexical_scope_after_statement_containing`, for an inner
/// element that is never a symbol (a regular expression), so that
/// `_inner_is_defined_by_outer` is always false.
fn element_is_in_lexical_scope_after_statement_containing(doc: &Doc, inner: Id, outer: Id) -> bool {
    if is_scope(doc, outer) {
        return inner_element_is_in_outer_scope_really(doc, inner, outer);
    }
    let Some(stmt) = doc.statement(outer) else {
        return false;
    };
    let mut last = stmt;
    while doc.class(last).is_node() {
        let Some(l) = doc.last_element(last) else {
            return false;
        };
        last = l;
    }
    let (Some(stmt_loc), Some(inner_loc)) = (doc.location(last), doc.location(inner)) else {
        return false;
    };
    if (stmt_loc.line, stmt_loc.character) >= (inner_loc.line, inner_loc.character) {
        return false;
    }
    let mut parent = stmt;
    while !is_scope(doc, parent) {
        let Some(p) = doc.parent(parent) else {
            return false;
        };
        parent = p;
    }
    descendant_of(doc, inner, parent)
}

/// `_inner_element_is_in_outer_scope_really`.
fn inner_element_is_in_outer_scope_really(doc: &Doc, inner: Id, outer: Id) -> bool {
    if !descendant_of(doc, inner, outer) {
        return false;
    }
    if doc.isa(outer, Class::StatementCompound) {
        let Some(first) = doc.schild(outer, 0) else {
            return false;
        };
        if matches!(doc.content(first).as_slice(), b"for" | b"foreach") {
            let mut next = first;
            while let Some(n) = doc.snext_sibling(next) {
                next = n;
                if doc.isa(next, Class::StructureList) {
                    return !descendant_of(doc, inner, next);
                }
            }
        }
    }
    true
}

/// `PPI::Element::descendant_of`: the element itself counts.
fn descendant_of(doc: &Doc, inner: Id, outer: Id) -> bool {
    let mut cursor = Some(inner);
    while let Some(c) = cursor {
        if c == outer {
            return true;
        }
        cursor = doc.parent(c);
    }
    false
}

/// `uses_module`: a `use`, `no` or `require` of the module.
fn uses_module(critic: &CriticDoc, module: &[u8]) -> bool {
    critic
        .find(Class::StatementInclude)
        .iter()
        .any(|&include| critic.doc.include_module(include) == module)
}

/// `PPIx::Regexp::Token::Code::ppi`: the code parsed with PPI (`None`
/// where `PPI::Document->new` fails).
fn code_ppi(re: &Regexp, code: regexp::NodeId) -> Option<Doc> {
    ppi::parse(&re.code_ppi_source(code), b"").ok()
}

/// `PPI::Node::first_token`.
fn first_token(doc: &Doc, id: Id) -> Option<Id> {
    let mut cursor = id;
    while doc.class(cursor).is_node() {
        cursor = doc.first_element(cursor)?;
    }
    Some(cursor)
}

/// `_compare_token_locations`, with a missing location as Perl's undef
/// (0 in a numeric comparison).
fn compare_locations(doc: &Doc, left: Id, right: Id) -> Ordering {
    match (doc.location(left), doc.location(right)) {
        (Some(l), Some(r)) => (l.line, l.character).cmp(&(r.line, r.character)),
        _ => Ordering::Equal,
    }
}

// ---- RequireExtendedFormatting and ProhibitComplexRegexes.

/// `get_match_string`.
fn match_string(doc: &Doc, elem: Id) -> Option<Vec<u8>> {
    doc.section_content(elem, 0)
}

/// `RequireExtendedFormatting`.
fn require_extended_formatting(
    settings: &Regexps,
    critic: &CriticDoc,
    elem: Id,
) -> Result<Vec<Found>, Fatal> {
    let Some(matched) = match_string(&critic.doc, elem) else {
        return Ok(Vec::new());
    };
    if matched.len() <= settings.minimum_regex_length {
        return Ok(Vec::new());
    }
    if !settings.strict
        && matched
            .iter()
            .all(|&c| c.is_ascii_alphanumeric() || c == b'_' || is_perl_space(c))
    {
        return Ok(Vec::new());
    }
    let re = regexp_of(critic, elem)?;
    if re.modifier_asserted(b"x") {
        return Ok(Vec::new());
    }
    Ok(found("Regular expression without \"/x\" flag", elem))
}

/// Perl's `\s` on a byte string.
const fn is_perl_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// `ProhibitComplexRegexes`.
fn prohibit_complex_regexes(
    settings: &Regexps,
    critic: &CriticDoc,
    elem: Id,
) -> Result<Vec<Found>, Fatal> {
    let length = match_string(&critic.doc, elem).map_or(0, |m| m.len());
    if settings.max_characters >= length {
        return Ok(Vec::new());
    }
    let re = regexp_of(critic, elem)?;
    if re.failures() > 0 {
        return Ok(Vec::new());
    }
    let Some(qr) = re.regular_expression() else {
        return Ok(Vec::new());
    };
    let mut length = 0;
    for token in re
        .children(qr)
        .into_iter()
        .flat_map(|child| re.tokens(child))
    {
        if !re.significant(token) {
            continue;
        }
        let size = re.content(token).len();
        let class = re.class(token);
        length += if class.isa(regexp::Class::TokenInterpolation) {
            size.min(4)
        } else if class.isa(regexp::Class::TokenLiteral) {
            size.min(7)
        } else {
            size
        };
    }
    if settings.max_characters >= length {
        return Ok(Vec::new());
    }
    Ok(found("Split long regexps into smaller qr// chunks", elem))
}

// ---- ProhibitUnusedCapture.

/// Perl's `@captures`: an array whose elements are defined or not.
#[derive(Default)]
struct Captures {
    len: usize,
    defined: BTreeSet<usize>,
}

impl Captures {
    /// `none { not defined } @captures`.
    fn all_defined(&self) -> bool {
        self.defined.len() == self.len
    }

    /// `$#captures = n - 1`.
    fn resize(&mut self, n: usize) {
        self.len = n;
        self.defined.retain(|&i| i < n);
    }

    /// `$captures->[n - 1] = 1`.
    fn set(&mut self, n: usize) {
        self.defined.insert(n - 1);
        self.len = self.len.max(n);
    }
}

/// What the capture search carries around (`$arg`).
struct Search<'a> {
    re: &'a Regexp,
    captures: Captures,
    /// Each name's capture numbers, `None` once a use is found.
    named: HashMap<Vec<u8>, Option<Vec<Option<usize>>>>,
    english: bool,
    negated: bool,
}

impl Search<'_> {
    /// `_record_numbered_capture`, with the regexp when negative numbers
    /// count from the end.
    fn record_numbered(&mut self, number: i64, relative: bool) {
        let mut number = number;
        if relative && number < 0 {
            number += i64::try_from(self.re.max_capture_number()).unwrap_or(i64::MAX) + 1;
        }
        if let Ok(n) = usize::try_from(number)
            && n > 0
        {
            self.captures.set(n);
        }
    }

    /// `_record_named_capture`.
    fn record_named(&mut self, name: &[u8]) {
        let Some(Some(numbers)) = self.named.get(name).cloned() else {
            return;
        };
        for number in numbers.into_iter().flatten() {
            self.record_numbered(i64::try_from(number).unwrap_or(i64::MAX), false);
        }
        self.named.insert(name.to_vec(), None);
    }

    /// The test `_enough_uses_in_regexp` and `_enough_magic` end with.
    fn enough(&self) -> bool {
        self.captures.all_defined() && self.named.values().all(Option::is_none)
    }

    /// `_record_subscripted_capture`.
    fn record_subscripted(&mut self, variable: &[u8], suffix: &[u8]) {
        static BRACED: LazyLock<Regex> = LazyLock::new(|| re(r"(?s-u)\A\{(.*?)\}"));
        static QUOTED: LazyLock<Regex> = LazyLock::new(|| re(r#"(?s-u)\A(?:"(.*?)"|'(.*?)')\z"#));
        static BRACKETED: LazyLock<Regex> = LazyLock::new(|| re(r"(?s-u)\A\[\s*([-+]?\d+)\s*\]"));
        if let Some(c) = BRACED.captures(suffix) {
            let name = c.get(1).map_or(&b""[..], |m| m.as_bytes());
            let name = QUOTED
                .captures(name)
                .and_then(|q| q.get(1).or_else(|| q.get(2)))
                .map_or(name, |m| m.as_bytes());
            self.record_named(name);
        } else if let Some(c) = BRACKETED.captures(suffix) {
            let mut number = c.get(1).map_or(0, |m| perl_integer(m.as_bytes()));
            if number >= 0 && variable == b"${^CAPTURE}" {
                number += 1;
            }
            self.record_numbered(number, true);
        }
    }

    const fn capture_reference(&self, name: &[u8]) -> bool {
        matches!(name, b"$+" | b"$-" | b"${^CAPTURE_ALL}" | b"${^CAPTURE}")
            || (self.english
                && matches!(
                    name,
                    b"$LAST_PAREN_MATCH" | b"$LAST_MATCH_START" | b"$LAST_MATCH_END"
                ))
    }

    const fn capture_array(&self, name: &[u8]) -> bool {
        matches!(name, b"@-" | b"@+" | b"@{^CAPTURE}")
            || (self.english && matches!(name, b"@LAST_MATCH_START" | b"@LAST_MATCH_END"))
    }

    const fn capture_hash(&self, name: &[u8]) -> bool {
        matches!(name, b"%-" | b"%+" | b"%{^CAPTURE}")
            || (self.english && matches!(name, b"%LAST_PAREN_MATCH"))
    }

    /// Every capture is used: `foreach my $num ( 1 .. @{$captures} )`.
    fn record_all_numbered(&mut self) {
        for n in 1..=self.captures.len {
            self.captures.set(n);
        }
    }
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

/// Perl's numeric value of a string of digits with an optional sign.
fn perl_integer(digits: &[u8]) -> i64 {
    let (negative, digits) = match digits.first() {
        Some(b'-') => (true, &digits[1..]),
        Some(b'+') => (false, &digits[1..]),
        _ => (false, digits),
    };
    let value = digits.iter().fold(0_i64, |acc, &d| {
        acc.saturating_mul(10).saturating_add(i64::from(d - b'0'))
    });
    if negative { -value } else { value }
}

/// `ProhibitUnusedCapture`.
fn prohibit_unused_capture(critic: &CriticDoc, elem: Id) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    if !doc.content(elem).contains(&b'(') {
        return Ok(Vec::new());
    }
    let re = regexp_of(critic, elem)?;
    if re.failures() > 0 {
        return Ok(Vec::new());
    }
    let ncaptures = re.max_capture_number();
    if ncaptures == 0 {
        return Ok(Vec::new());
    }
    let mut named: HashMap<Vec<u8>, Option<Vec<Option<usize>>>> = HashMap::new();
    for structure in re.find(regexp::Class::StructureNamedCapture) {
        named
            .entry(re.capture_name(structure))
            .or_insert_with(|| Some(Vec::new()))
            .get_or_insert_with(Vec::new)
            .push(re.capture_number(structure));
    }
    let mut search = Search {
        re: &re,
        captures: Captures {
            len: ncaptures,
            defined: BTreeSet::new(),
        },
        named,
        english: uses_module(critic, b"English"),
        negated: false,
    };
    if enough_uses_in_regexp(&mut search)? {
        return Ok(Vec::new());
    }
    if re.modifier_asserted(b"g") && !check_if_in_while_condition_or_block(doc, elem) {
        search.captures.resize(100);
    }
    if search.named.is_empty() {
        if enough_assignments(doc, elem, &mut search)? {
            return Ok(Vec::new());
        }
        if is_in_slurpy_array_context(doc, elem)? {
            return Ok(Vec::new());
        }
    }
    check_for_magic(doc, elem, &mut search)?;
    if search.enough() {
        return Ok(Vec::new());
    }
    Ok(found(
        "Only use a capturing group if you plan to use the captured value",
        elem,
    ))
}

/// `_enough_uses_in_regexp`.
fn enough_uses_in_regexp(search: &mut Search<'_>) -> Result<bool, Fatal> {
    let re = search.re;
    for token in re.find(regexp::Class::TokenReference) {
        if re.reference_is_named(token) {
            search.record_named(&re.reference_name(token));
        } else if let Some(absolute) = re.reference_absolute(token) {
            search.record_numbered(i64::try_from(absolute).unwrap_or(i64::MAX), false);
        }
    }
    for token in re.find(regexp::Class::TokenCode) {
        let Some(ppi) = code_ppi(re, token) else {
            continue;
        };
        check_node_children(&ppi, DOCUMENT, search, &Checker::new(None))?;
    }
    Ok(search.enough())
}

/// `_enough_assignments`.
fn enough_assignments(doc: &Doc, elem: Id, search: &mut Search<'_>) -> Result<bool, Fatal> {
    let mut psib = doc.sprevious_sibling(elem);
    loop {
        let Some(p) = psib else {
            return Ok(false);
        };
        if doc.isa(p, Class::Operator) {
            match doc.text(p) {
                b"=" => break,
                b"!~" => return Ok(false),
                _ => {}
            }
        }
        psib = doc.sprevious_sibling(p);
    }
    let Some(psib) = psib.and_then(|p| doc.sprevious_sibling(p)) else {
        return Ok(false);
    };
    if doc.isa(psib, Class::Symbol) {
        if symbol_is_slurpy(doc, psib) {
            return Ok(true);
        }
    } else if doc.isa(psib, Class::StructureBlock) {
        if is_preceded_by_array_or_hash_cast(doc, psib) {
            return Ok(true);
        }
    } else if doc.isa(psib, Class::StructureList) {
        let mut args = doc.schildren(psib);
        if args.is_empty() {
            return Ok(true);
        }
        if args.len() == 1 && doc.isa(args[0], Class::StatementExpression) {
            args = doc.schildren(args[0]);
        }
        let nodes: Vec<Node> = args.into_iter().map(Node::Elem).collect();
        for (i, part) in split_nodes_on_comma(doc, &nodes).into_iter().enumerate() {
            let super::utils::Arg::Nodes(part) = part else {
                continue;
            };
            let Some(part) = part else {
                return Err("Can't use an undefined value as an ARRAY reference".to_string());
            };
            if let [Node::Elem(var)] = part.as_slice()
                && (doc.isa(*var, Class::Symbol) || doc.isa(*var, Class::Cast))
                && has_sigil(doc, *var, b'@')
            {
                return Ok(true);
            }
            search.record_numbered(i64::try_from(i + 1).unwrap_or(i64::MAX), false);
        }
    }
    Ok(search.captures.all_defined())
}

/// `_has_array_sigil` and `_has_hash_sigil`.
fn has_sigil(doc: &Doc, elem: Id, sigil: u8) -> bool {
    doc.text(elem).first() == Some(&sigil)
}

/// `_symbol_is_slurpy`.
fn symbol_is_slurpy(doc: &Doc, symbol: Id) -> bool {
    has_sigil(doc, symbol, b'@')
        || has_sigil(doc, symbol, b'%')
        || is_preceded_by_array_or_hash_cast(doc, symbol)
}

/// `_is_preceded_by_array_or_hash_cast`.
fn is_preceded_by_array_or_hash_cast(doc: &Doc, elem: Id) -> bool {
    let mut psib = doc.sprevious_sibling(elem);
    let mut cast = None;
    while let Some(p) = psib.filter(|&p| doc.isa(p, Class::Cast)) {
        cast = Some(p);
        psib = doc.sprevious_sibling(p);
    }
    cast.is_some_and(|c| matches!(doc.text(c).first(), Some(b'@' | b'%')))
}

/// `_is_in_slurpy_array_context`.
fn is_in_slurpy_array_context(doc: &Doc, elem: Id) -> Result<bool, Fatal> {
    let mut psib = doc.sprevious_sibling(elem);
    if let Some(p) = psib
        && doc.content(p) == b"=~"
    {
        psib = doc.sprevious_sibling(p);
    }
    let Some(psib) = psib else {
        let Some(mut parent) = doc.parent(elem) else {
            return Ok(false);
        };
        if doc.isa(parent, Class::Statement) {
            let Some(p) = doc.parent(parent) else {
                return Ok(false);
            };
            parent = p;
        }
        if doc.isa(parent, Class::StructureList) {
            let Some(statement) = doc.statement(parent) else {
                return Ok(true);
            };
            if !doc.isa(statement, Class::StatementCompound)
                || doc.compound_type(statement)? != Some("foreach")
            {
                return Ok(true);
            }
        }
        if doc.isa(parent, Class::StructureConstructor) {
            return Ok(true);
        }
        if doc.isa(parent, Class::StructureBlock)
            && doc.statement(elem).is_some()
            && doc.statement(elem) == doc.schildren(parent).last().copied()
        {
            return Ok(true);
        }
        return Ok(false);
    };
    if doc.isa(psib, Class::Operator) {
        return Ok(doc.text(psib) == b",");
    }
    Ok(true)
}

/// `_check_for_magic`.
fn check_for_magic(doc: &Doc, elem: Id, search: &mut Search<'_>) -> Result<(), Fatal> {
    if let Some(prior) = doc.sprevious_sibling(elem) {
        search.negated = doc.isa(prior, Class::Operator) && doc.text(prior) == b"!~";
    }
    if !check_rest_of_statement(doc, elem, search)? {
        return Ok(());
    }
    let mut parent = doc.parent(elem);
    while let Some(p) = parent.filter(|&p| !doc.isa(p, Class::StatementSub)) {
        if !check_rest_of_statement(doc, p, search)? {
            return Ok(());
        }
        parent = doc.parent(p);
    }
    Ok(())
}

/// `_check_if_in_while_condition_or_block`.
fn check_if_in_while_condition_or_block(doc: &Doc, elem: Id) -> bool {
    let Some(parent) = doc.parent(elem).filter(|&p| doc.isa(p, Class::Statement)) else {
        return false;
    };
    let Some(mut item) = doc.parent(parent) else {
        return false;
    };
    if doc.isa(item, Class::StructureBlock) {
        let Some(i) = doc.sprevious_sibling(item) else {
            return false;
        };
        item = i;
    }
    if !doc.isa(item, Class::StructureCondition) {
        return false;
    }
    doc.sprevious_sibling(item)
        .is_some_and(|w| doc.isa(w, Class::Word) && doc.text(w) == b"while")
}

/// The code snippet `_make_regexp_checker` manufactures: whether the scan
/// for capture variables stops at a token.
struct Checker {
    /// Made from a parent snippet that returned false: always false.
    never: bool,
    check: bool,
    precedence: u32,
}

impl Checker {
    /// `_make_regexp_checker($parent)`.
    const fn new(parent: Option<&Self>) -> Self {
        Self {
            never: match parent {
                Some(p) => p.never || !p.check,
                None => false,
            },
            check: true,
            precedence: 0,
        }
    }

    /// The snippet called on an element.
    fn stops_at(&mut self, doc: &Doc, elem: Id) -> bool {
        if self.never {
            return false;
        }
        if doc.isa(elem, Class::Regexp) {
            return !regexp_is_in_split(doc, elem) && self.check;
        }
        if doc.isa(elem, Class::Structure) && doc.text(elem) == b";" {
            self.check = true;
            self.precedence = 0;
            return false;
        }
        if !doc.isa(elem, Class::Operator) {
            return false;
        }
        let content = doc.text(elem);
        let check = match content {
            b"||" | b"//" | b"or" => false,
            b"and" => true,
            _ => return false,
        };
        let Some(precedence) = precedence_of(content) else {
            return false;
        };
        if precedence >= self.precedence {
            self.precedence = precedence;
            self.check = check;
        }
        false
    }
}

/// `_regexp_is_in_split`.
fn regexp_is_in_split(doc: &Doc, elem: Id) -> bool {
    doc.sprevious_sibling(elem)
        .is_some_and(|prev| doc.isa(prev, Class::Word) && doc.text(prev) == b"split")
}

/// `_check_rest_of_statement`.
fn check_rest_of_statement(doc: &Doc, elem: Id, search: &mut Search<'_>) -> Result<bool, Fatal> {
    let mut checker = Checker::new(None);
    let mut nsib = doc.snext_sibling(elem);
    if search.negated && is_condition_of_if_statement(doc, elem) {
        while let Some(n) = nsib.filter(|&n| !doc.isa(n, Class::StructureBlock)) {
            nsib = doc.snext_sibling(n);
        }
        nsib = nsib.and_then(|n| doc.snext_sibling(n));
    }
    while let Some(n) = nsib {
        if checker.stops_at(doc, n) {
            return Ok(false);
        }
        if doc.class(n).is_node() {
            if !check_node_children(doc, n, search, &checker)? {
                return Ok(false);
            }
        } else {
            mark_magic(doc, n, search);
        }
        nsib = doc.snext_sibling(n);
    }
    Ok(true)
}

/// `_is_condition_of_if_statement`.
fn is_condition_of_if_statement(doc: &Doc, elem: Id) -> bool {
    doc.isa(elem, Class::StructureCondition)
        && doc
            .sprevious_sibling(elem)
            .is_some_and(|w| doc.isa(w, Class::Word) && matches!(doc.text(w), b"if" | b"elsif"))
}

/// `_check_node_children`.
fn check_node_children(
    doc: &Doc,
    elem: Id,
    search: &mut Search<'_>,
    parent: &Checker,
) -> Result<bool, Fatal> {
    let mut checker = Checker::new(Some(parent));
    for child in doc.schildren(elem) {
        if checker.stops_at(doc, child) {
            return Ok(false);
        }
        if doc.class(child).is_node() {
            if !check_node_children(doc, child, search, &checker)? {
                return Ok(false);
            }
        } else {
            mark_magic(doc, child, search);
        }
    }
    Ok(true)
}

/// `_mark_magic`.
fn mark_magic(doc: &Doc, elem: Id, search: &mut Search<'_>) {
    static SINGLE_QUOTED_HEREDOC: LazyLock<Regex> = LazyLock::new(|| re(r"(?s-u)\A<<~?\s*'"));
    if is_double_quotish_element(doc, elem) {
        mark_magic_in_content(&doc.content(elem), search);
        return;
    }
    if doc.isa(elem, Class::HereDoc) {
        if !SINGLE_QUOTED_HEREDOC.is_match(&doc.content(elem)) {
            let body: Vec<u8> = doc.elems[elem]
                .heredoc
                .as_ref()
                .map(|h| h.heredoc.concat())
                .unwrap_or_default();
            mark_magic_in_content(&body, search);
        }
        return;
    }
    let content = doc.content(elem);
    if !(doc.isa(elem, Class::Magic)
        || search.capture_reference(&content)
        || search.capture_array(&content)
        || search.capture_hash(&content))
    {
        return;
    }
    if content.len() > 1 && content[0] == b'$' && content[1].is_ascii_digit() {
        let digits: Vec<u8> = content[1..]
            .iter()
            .copied()
            .take_while(u8::is_ascii_digit)
            .collect();
        let number = perl_integer(&digits);
        if number > 0 && usize::try_from(number).is_ok_and(|n| n <= search.captures.len) {
            search.record_numbered(number, false);
        }
    } else if search.capture_array(&content) {
        search.record_all_numbered();
    } else if search.capture_hash(&content) {
        let names: Vec<Vec<u8>> = search.named.keys().cloned().collect();
        for name in names {
            search.record_named(&name);
        }
    } else if search.capture_reference(&content)
        && let Some(subscript) = doc
            .snext_sibling(elem)
            .filter(|&s| doc.isa(s, Class::StructureSubscript))
    {
        search.record_subscripted(&content, &doc.content(subscript));
    }
}

/// `_mark_magic_in_content`.
fn mark_magic_in_content(content: &[u8], search: &mut Search<'_>) {
    static VARIABLE: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?s-u)[$@](?:\{\^?(?:\w+|.)\}|\w+|.)"));
    static SUBSCRIPT: LazyLock<Regex> = LazyLock::new(|| re(r"(?s-u)\A(?:\{[^}]+\}|\[[^\]]\])"));
    static NUMBERED: LazyLock<Regex> = LazyLock::new(|| re(r"(?s-u)\A\$(\d+)\z"));
    let mut pos = 0;
    while let Some(m) = VARIABLE.find_at(content, pos) {
        pos = m.end();
        let mut name = m.as_bytes().to_vec();
        if name.get(1) == Some(&b'{') && name.get(2) != Some(&b'^') {
            name.remove(1);
            if name.last() == Some(&b'}') {
                name.pop();
            }
        }
        if let Some(c) = NUMBERED.captures(&name) {
            let number = c.get(1).map_or(0, |d| perl_integer(d.as_bytes()));
            if number > 0 && usize::try_from(number).is_ok_and(|n| n <= search.captures.len) {
                search.record_numbered(number, false);
            }
        } else if search.capture_array(&name) {
            search.record_all_numbered();
        } else if search.capture_reference(&name)
            && let Some(s) = SUBSCRIPT.find(&content[pos..])
        {
            let suffix = s.as_bytes().to_vec();
            pos += s.end();
            search.record_subscripted(&name, &suffix);
        }
    }
}

/// `_is_double_quotish_element`.
fn is_double_quotish_element(doc: &Doc, elem: Id) -> bool {
    static SINGLE_QUOTED_QX: LazyLock<Regex> = LazyLock::new(|| re(r"(?s-u)\Aqx\s*'"));
    if doc.isa(elem, Class::QuoteLikeCommand) {
        return !SINGLE_QUOTED_QX.is_match(&doc.content(elem));
    }
    [
        Class::QuoteDouble,
        Class::QuoteInterpolate,
        Class::QuoteLikeBacktick,
        Class::QuoteLikeReadline,
    ]
    .into_iter()
    .any(|class| doc.isa(elem, class))
}

// ---- ProhibitUnusedVariables and PPIx::QuoteLike::Utils.

/// `ProhibitUnusedVariables`.
fn prohibit_unused_variables(critic: &CriticDoc) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    let mut usage: HashMap<Vec<u8>, usize> = HashMap::new();
    symbol_usage(&mut usage, doc)?;
    for class in [
        Class::RegexpMatch,
        Class::RegexpSubstitute,
        Class::QuoteLikeRegexp,
    ] {
        for &regex in critic.find(class) {
            let re = regexp_of(critic, regex)?;
            if re.failures() > 0 {
                continue;
            }
            for code in re.find(regexp::Class::TokenCode) {
                if let Some(subdoc) = code_ppi(&re, code) {
                    symbol_usage(&mut usage, &subdoc)?;
                }
            }
        }
    }
    if usage.is_empty() {
        return Ok(Vec::new());
    }
    let mut violations = Vec::new();
    for &declaration in critic.find(Class::StatementVariable) {
        if doc.declaration_type(declaration, true).as_deref() != Some(b"my")
            || doc
                .schildren(declaration)
                .iter()
                .any(|&c| doc.content(c) == b"=")
        {
            continue;
        }
        for variable in our_variables(doc, declaration) {
            if usage.get(&variable) == Some(&1) {
                let mut description = b"\"".to_vec();
                description.extend(&variable);
                description.extend(b"\" is declared but not used.");
                violations.extend(found(description, declaration));
            }
        }
    }
    Ok(violations)
}

/// Every element of a class in a document, in `find` order.
fn find_all(doc: &Doc, class: Class) -> Vec<Id> {
    doc.find(DOCUMENT, |d, e| Some(d.isa(e, class)))
}

/// `_get_symbol_usage`.
fn symbol_usage(usage: &mut HashMap<Vec<u8>, usize>, doc: &Doc) -> Result<(), Fatal> {
    let symbols = find_all(doc, Class::Symbol);
    if symbols.is_empty() {
        return Ok(());
    }
    for symbol in symbols {
        *usage.entry(symbol_name(doc, symbol)).or_default() += 1;
    }
    for class in [
        Class::QuoteDouble,
        Class::QuoteInterpolate,
        Class::QuoteLikeBacktick,
        Class::QuoteLikeCommand,
        Class::QuoteLikeReadline,
        Class::HereDoc,
    ] {
        for string in find_all(doc, class) {
            for variable in string_variables(doc, string)? {
                *usage.entry(variable).or_default() += 1;
            }
        }
    }
    Ok(())
}

/// `PPIx::QuoteLike->new($elem)`.
pub fn parse_string(doc: &Doc, elem: Id) -> quotelike::QuoteLike {
    let content = doc.content(elem);
    let body;
    let source = match doc.elems[elem].heredoc.as_deref() {
        Some(data) if doc.isa(elem, Class::HereDoc) => {
            body = data.heredoc.concat();
            quotelike::Source::HereDoc {
                content: &content,
                body: &body,
                terminator: &data.terminator,
            }
        }
        _ if doc.isa(elem, Class::HereDoc) => quotelike::Source::HereDoc {
            content: &content,
            body: b"",
            terminator: b"",
        },
        _ => quotelike::Source::Content(&content),
    };
    quotelike::parse(source)
}

/// `PPIx::QuoteLike->new($elem)` and its `variables`: empty where `new`
/// fails or the string does not interpolate.
fn string_variables(doc: &Doc, elem: Id) -> Result<HashSet<Vec<u8>>, Fatal> {
    let mut variables = HashSet::new();
    let string = parse_string(doc, elem);
    if !string.interpolates() {
        return Ok(variables);
    }
    for code in string.interpolation_ppi_sources() {
        let Ok(ppi) = ppi::parse(&code, b"") else {
            return Err("Argument must be an object".to_string());
        };
        variables.extend(ppix_variables(&ppi)?);
    }
    Ok(variables)
}

/// `PPIx::QuoteLike::Utils::__variables` on a PPI document.
fn ppix_variables(doc: &Doc) -> Result<HashSet<Vec<u8>>, Fatal> {
    static VARIABLE: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r##"(?s-u)\A(?:[[:alpha:]_]\w*(?:::[[:alpha:]_]\w*)*|\^[A-Z_]|[0-9]+|[-!"#$%&'()+,./:;<=>?\[\\\]^_`{|}~])\z"##,
        )
    });
    let mut variables = HashSet::new();
    for symbol in find_all(doc, Class::Symbol) {
        if is_bareword_subscript(doc, symbol) {
            continue;
        }
        variables.insert(
            name_from_misparsed_magic(doc, symbol).unwrap_or_else(|| symbol_name(doc, symbol)),
        );
    }
    for elem in find_all(doc, Class::ArrayIndex) {
        let content = doc.content(elem);
        if let Some(rest) = content.strip_prefix(b"$#") {
            variables.insert([b"@", rest].concat());
        }
    }
    for block in find_all(doc, Class::StructureBlock) {
        let Some(cast) = doc
            .sprevious_sibling(block)
            .filter(|&p| doc.isa(p, Class::Cast))
        else {
            continue;
        };
        let sigil = doc.content(cast);
        if !matches!(sigil.as_slice(), b"@" | b"$" | b"%") {
            continue;
        }
        let kids = doc.schildren(block);
        if !kids.is_empty() {
            if kids.len() != 1 || !doc.isa(kids[0], Class::Statement) {
                continue;
            }
            let name: Vec<u8> = doc.elems[kids[0]]
                .children
                .iter()
                .flat_map(|&c| doc.content(c))
                .collect();
            if VARIABLE.is_match(&name) {
                variables.insert([sigil.as_slice(), &name].concat());
            }
            continue;
        }
        let Some(stmt) = doc.statement(block) else {
            continue;
        };
        let unmatched =
            |id: Id| doc.isa(id, Class::StatementUnmatchedBrace) && doc.content(id) == b"}";
        if let Some(finish) = doc.elems[block].finish {
            if doc.next_sibling(stmt).is_some_and(unmatched) {
                variables.insert([sigil.as_slice(), &doc.content(finish)].concat());
            }
        } else if let Some(next) = doc.next_sibling(stmt)
            && doc.next_sibling(next).is_some_and(unmatched)
        {
            variables.insert([sigil.as_slice(), &doc.content(next)].concat());
        }
    }
    for class in [
        Class::Quote,
        Class::QuoteLikeBacktick,
        Class::QuoteLikeCommand,
        Class::QuoteLikeReadline,
        Class::HereDoc,
    ] {
        for elem in find_all(doc, class) {
            variables.extend(string_variables(doc, elem)?);
        }
    }
    for class in [
        Class::QuoteLikeRegexp,
        Class::RegexpMatch,
        Class::RegexpSubstitute,
    ] {
        for elem in find_all(doc, class) {
            let re = regexp::parse(&doc.content(elem), &[]).ok_or_else(regexp_died)?;
            for code in re.find(regexp::Class::TokenCode) {
                let Some(ppi) = code_ppi(&re, code) else {
                    return Err("Argument must be an object".to_string());
                };
                variables.extend(ppix_variables(&ppi)?);
            }
        }
    }
    Ok(variables)
}

/// `_is_bareword_subscript`.
fn is_bareword_subscript(doc: &Doc, elem: Id) -> bool {
    let content = doc.content(elem);
    if content.is_empty()
        || !content
            .iter()
            .all(|&c| c.is_ascii_alphanumeric() || c == b'_')
    {
        return false;
    }
    let Some(parent) = doc
        .parent(elem)
        .filter(|&p| doc.isa(p, Class::Statement) && doc.elems[p].children.len() == 1)
    else {
        return false;
    };
    let Some(grand) = doc.parent(parent).filter(|&g| {
        (doc.isa(g, Class::StructureSubscript) || doc.isa(g, Class::StructureBlock))
            && doc.elems[g].children.len() == 1
    }) else {
        return false;
    };
    doc.elems[grand]
        .start
        .is_some_and(|s| doc.isa(s, Class::Structure) && doc.content(s) == b"{")
}

/// `_name_from_misparsed_magic`.
fn name_from_misparsed_magic(doc: &Doc, elem: Id) -> Option<Vec<u8>> {
    if !doc.isa(elem, Class::Magic) {
        return None;
    }
    match doc.content(elem).as_slice() {
        b"$$" => {
            let next = doc
                .snext_sibling(elem)
                .filter(|&n| doc.isa(n, Class::StructureSubscript))?;
            doc.elems[next].start.filter(|&s| doc.content(s) == b"{")?;
            let mut kids = doc.schildren(next);
            if kids.len() == 1 && doc.isa(kids[0], Class::Statement) {
                kids = doc.schildren(kids[0]);
            }
            if kids.len() == 1 {
                Some([b"$".as_slice(), &doc.content(kids[0])].concat())
            } else {
                Some(doc.content(elem))
            }
        }
        b"$}" => {
            let stmt = doc.parent(elem).filter(|&s| doc.isa(s, Class::Statement))?;
            let block = doc
                .parent(stmt)
                .filter(|&b| doc.isa(b, Class::StructureBlock) && doc.elems[b].finish.is_none())?;
            let sigil = doc
                .sprevious_sibling(block)
                .filter(|&c| doc.isa(c, Class::Cast))?;
            let mut name = doc.content(sigil);
            for &child in &doc.elems[stmt].children {
                name.extend(doc.content(child));
            }
            name.pop();
            Some(name)
        }
        _ => None,
    }
}

// ---- ProhibitUnusedPrivateSubroutines.

/// `ProhibitUnusedPrivateSubroutines`.
fn prohibit_unused_private_subroutines(
    settings: &Regexps,
    critic: &CriticDoc,
    elem: Id,
) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    if settings
        .skip_when_using
        .iter()
        .any(|m| uses_module(critic, m))
    {
        return Ok(Vec::new());
    }
    let has_block = doc
        .schildren(elem)
        .last()
        .is_some_and(|&last| doc.isa(last, Class::StructureBlock));
    if !has_block {
        return Ok(Vec::new());
    }
    let name = doc.sub_name(elem);
    if name.is_empty() || name.windows(2).any(|w| w == b"::") || settings.allow.contains(&name) {
        return Ok(Vec::new());
    }
    if settings
        .allow_name
        .as_ref()
        .is_some_and(|r| r.is_match(&name))
    {
        return Ok(Vec::new());
    }
    if !settings
        .private_name
        .as_ref()
        .is_some_and(|r| r.is_match(&name))
    {
        return Ok(Vec::new());
    }
    if find_sub_call_in_document(critic, elem, &name)?
        || find_sub_reference_in_document(critic, elem, &name)
        || find_sub_overload_in_document(critic, &name)?
    {
        return Ok(Vec::new());
    }
    let mut description = b"Private subroutine/method '".to_vec();
    description.extend(&name);
    description.extend(b"' declared but not used");
    Ok(found(description, elem))
}

/// Whether a use found by location is outside the subroutine.
fn outside(doc: &Doc, usage: Id, start: Option<Id>, finish: Option<Id>) -> bool {
    start.is_some_and(|s| compare_locations(doc, usage, s) == Ordering::Less)
        || finish.is_some_and(|f| compare_locations(doc, f, usage) == Ordering::Less)
}

/// `_find_sub_call_in_document`.
fn find_sub_call_in_document(critic: &CriticDoc, elem: Id, name: &[u8]) -> Result<bool, Fatal> {
    let doc = &critic.doc;
    let start = first_token(doc, elem);
    let finish = doc.last_token(elem);
    for &usage in critic.find(Class::Word) {
        if doc.text(usage) == name
            && (is_function_call(doc, usage) || is_method_call(doc, usage))
            && outside(doc, usage, start, finish)
        {
            return Ok(true);
        }
    }
    for class in [
        Class::RegexpMatch,
        Class::RegexpSubstitute,
        Class::QuoteLikeRegexp,
    ] {
        for &regexp in critic.find(class) {
            let inside = start.is_none_or(|s| compare_locations(doc, regexp, s) != Ordering::Less)
                && finish.is_none_or(|f| compare_locations(doc, f, regexp) != Ordering::Less);
            if !inside && find_sub_usage_in_regexp(critic, name, regexp)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// `_find_sub_usage_in_regexp`.
fn find_sub_usage_in_regexp(critic: &CriticDoc, name: &[u8], regexp: Id) -> Result<bool, Fatal> {
    let re = regexp_of(critic, regexp)?;
    if re.failures() > 0 {
        return Ok(false);
    }
    Ok(re.find(regexp::Class::TokenCode).into_iter().any(|code| {
        code_ppi(&re, code).is_some_and(|ppi| {
            find_all(&ppi, Class::Word).into_iter().any(|word| {
                ppi.text(word) == name
                    && (is_function_call(&ppi, word) || is_method_call(&ppi, word))
            })
        })
    }))
}

/// `_find_sub_reference_in_document`.
fn find_sub_reference_in_document(critic: &CriticDoc, elem: Id, name: &[u8]) -> bool {
    let doc = &critic.doc;
    let start = first_token(doc, elem);
    let finish = doc.last_token(elem);
    let symbol = [b"&", name].concat();
    for &usage in critic.find(Class::Symbol) {
        if doc.content(usage) != symbol {
            continue;
        }
        let prior = doc.sprevious_sibling(usage);
        if prior.is_some_and(|p| doc.isa(p, Class::Cast) && doc.content(p) == b"\\") {
            return true;
        }
        let goto = prior.is_some_and(|p| doc.isa(p, Class::Word) && doc.content(p) == b"goto");
        if (is_function_call(doc, usage) || goto) && outside(doc, usage, start, finish) {
            return true;
        }
    }
    false
}

/// `_find_sub_overload_in_document`.
fn find_sub_overload_in_document(critic: &CriticDoc, name: &[u8]) -> Result<bool, Fatal> {
    let doc = &critic.doc;
    for &usage in critic.find(Class::StatementInclude) {
        if doc.include_module(usage) != b"overload" {
            continue;
        }
        for (i, arg) in include_arguments(doc, usage).into_iter().enumerate() {
            if i % 2 == 0 {
                continue;
            }
            let Some(arg) = arg else {
                return Err("Can't use an undefined value as an ARRAY reference".to_string());
            };
            let [element] = arg.as_slice() else {
                continue;
            };
            if doc.isa(*element, Class::Quote) {
                if doc.quote_string(*element) == name {
                    return Ok(true);
                }
            } else if doc.isa(*element, Class::Word) && doc.content(*element) == name {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// `_get_include_arguments`: the arguments split on commas, a hole where
/// two commas meet.
fn include_arguments(doc: &Doc, include: Id) -> Vec<Option<Vec<Id>>> {
    let mut arguments = Vec::new();
    for arg in doc.include_arguments(include) {
        expand_element(doc, arg, &mut arguments);
    }
    let mut elements: Vec<Option<Vec<Id>>> = Vec::new();
    let mut inx = 0;
    for element in arguments {
        if doc.isa(element, Class::Operator) && matches!(doc.text(element), b"," | b"=>") {
            inx += 1;
        } else {
            while elements.len() <= inx {
                elements.push(None);
            }
            elements[inx].get_or_insert_with(Vec::new).push(element);
        }
    }
    elements
}

/// `_expand_element`: a node's children, flattened, braces dropped.
fn expand_element(doc: &Doc, element: Id, out: &mut Vec<Id>) {
    if doc.class(element).is_node() {
        for &child in &doc.elems[element].children {
            expand_element(doc, child, out);
        }
    } else if doc.significant(element) {
        out.push(element);
    }
}
