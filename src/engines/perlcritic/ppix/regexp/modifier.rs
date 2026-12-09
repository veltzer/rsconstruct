//! Modifier bookkeeping: `PPIx::Regexp::Token::Modifier`'s
//! `__aggregate_modifiers`, `__asserts` and `__PPIX_TOKENIZER__modifier_modify`.

use std::collections::BTreeMap;

/// The key `MODIFIER_GROUP_MATCH_SEMANTICS`: `a`, `aa`, `d`, `l` and `u`
/// share one slot.
const MATCH_SEMANTICS: &[u8] = b"match_semantics";

/// A value in a modifier hash: a count, a match semantics string, or undef
/// (a modifier that was turned off).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ModVal {
    /// A count: `x` is 1, `xx` is 2, and a negated modifier is 0.
    Num(u64),
    /// The match semantics: `a`, `aa`, `d`, `l` or `u`.
    Str(Vec<u8>),
    /// Perl's undef.
    Undef,
}

impl ModVal {
    /// Perl truth of the value.
    pub const fn truthy(&self) -> bool {
        match self {
            Self::Num(n) => *n != 0,
            Self::Str(s) => !s.is_empty(),
            Self::Undef => false,
        }
    }
}

/// A hash of modifier name to value (`present` in the Perl).
pub type ModHash = BTreeMap<Vec<u8>, ModVal>;

/// Whether `modifier` is one of the match semantics (`%aggregate`).
const fn is_aggregate(modifier: &[u8]) -> bool {
    matches!(modifier, b"a" | b"aa" | b"d" | b"l" | b"u")
}

/// `split qr{-}, $s`: trailing empty fields are dropped.
fn split_dash(s: &[u8]) -> Vec<&[u8]> {
    let mut parts: Vec<&[u8]> = s.split(|&b| b == b'-').collect();
    while parts.last().is_some_and(|p| p.is_empty()) {
        parts.pop();
    }
    parts
}

/// `__aggregate_modifiers`: fold a list of modifier strings (`i-x`,
/// `?^i:`, `/msx`) into one hash.
pub fn aggregate_modifiers(mods: &[Vec<u8>]) -> ModHash {
    let mut present = ModHash::new();
    for original in mods {
        let skip = original
            .iter()
            .take_while(|&&b| matches!(b, b'?' | b'/' | b'('))
            .count();
        let content = &original[skip..];
        if content.first() == Some(&b'^') {
            present.insert(MATCH_SEMANTICS.to_vec(), ModVal::Str(b"d".to_vec()));
            for key in [b"i", b"s", b"m", b"x"] {
                present.insert(key.to_vec(), ModVal::Num(0));
            }
        }
        let mut joined = Vec::new();
        for (i, part) in split_dash(content).into_iter().enumerate() {
            if i > 0 {
                joined.push(b'-');
            }
            let mut sorted = part.to_vec();
            sorted.sort_unstable();
            joined.extend(sorted);
        }
        let mut value: u64 = 1;
        let mut pos = 0;
        while pos < joined.len() {
            let ch = joined[pos];
            if !(ch.is_ascii_alphabetic() || ch == b'-') {
                pos += 1;
                continue;
            }
            let mut end = pos + 1;
            while end < joined.len() && joined[end] == ch {
                end += 1;
            }
            let run = &joined[pos..end];
            if run == b"-" {
                value = 0;
            } else if is_aggregate(run) {
                let slot = if value == 0 {
                    ModVal::Undef
                } else {
                    ModVal::Str(run.to_vec())
                };
                present.insert(MATCH_SEMANTICS.to_vec(), slot);
            } else {
                present.insert(vec![ch], ModVal::Num(value * (end - pos) as u64));
            }
            pos = end;
        }
    }
    present
}

/// `__asserts` with a wild card: the number of times a one-letter modifier
/// was asserted (`x*`), or for a match semantics letter how many times it
/// repeats.
pub fn asserts_count(present: &ModHash, modifier: u8) -> u64 {
    if is_aggregate(&[modifier]) {
        let Some(ModVal::Str(aggr)) = present.get(MATCH_SEMANTICS) else {
            return 0;
        };
        if aggr.iter().all(|&b| b == modifier) {
            aggr.len() as u64
        } else {
            0
        }
    } else {
        match present.get([modifier].as_slice()) {
            Some(ModVal::Num(n)) => *n,
            _ => 0,
        }
    }
}

/// `__asserts` without a wild card. `None` stands for the exception Perl
/// raises for a wild card on a multi-character modifier.
pub fn asserts(present: &ModHash, modifier: &[u8]) -> Option<bool> {
    let (name, wild) = match modifier.split_last() {
        Some((b'*', rest)) => (rest, true),
        _ => (modifier, false),
    };
    if wild && name.len() != 1 {
        return None;
    }
    if is_aggregate(name) {
        if wild {
            return Some(asserts_count(present, name[0]) > 0);
        }
        return Some(matches!(present.get(MATCH_SEMANTICS), Some(ModVal::Str(s)) if s == name));
    }
    let Some(&first) = name.first() else {
        return Some(false);
    };
    if wild {
        return Some(asserts_count(present, first) > 0);
    }
    Some(
        matches!(present.get([first].as_slice()), Some(ModVal::Num(n)) if *n != 0 && *n == name.len() as u64),
    )
}

/// `__PPIX_TOKENIZER__modifier_modify`: merge hashes left to right, a true
/// value setting a key and a false one removing it.
pub fn modify(current: &ModHash, args: &ModHash) -> ModHash {
    let mut merged = ModHash::new();
    for hash in [current, args] {
        for (key, val) in hash {
            if val.truthy() {
                merged.insert(key.clone(), val.clone());
            } else {
                merged.remove(key);
            }
        }
    }
    merged
}
