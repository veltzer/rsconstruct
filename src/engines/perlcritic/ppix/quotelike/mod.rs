//! A port of `PPIx::QuoteLike` 0.023 down to what the policy
//! `Variables::ProhibitUnusedVariables` needs from it.
//!
//! That is the parse of a quote-like string into tokens, and for each
//! interpolation the text that `PPIx::QuoteLike::Token::Interpolation::ppi`
//! hands to `PPI::Document->new`.
//!
//! Everything works on bytes, as the Perl module does on a string with no
//! encoding (`$arg{encoding}` unset and no BOM or `use utf8` in the
//! document).

mod enclosed;
mod interpolation;
mod normalize;
mod parse;

pub use self::normalize::normalize_interpolation_for_ppi;
pub use self::parse::parse;

/// What `PPIx::QuoteLike->new` reads from a `PPI::Element`
/// (`_stringify_source`).
#[derive(Clone, Copy, Debug)]
pub enum Source<'a> {
    /// A `PPI::Token::Quote`, `PPI::Token::QuoteLike::Backtick`,
    /// `PPI::Token::QuoteLike::Command` or `PPI::Token::QuoteLike::Readline`:
    /// its `content`.
    Content(&'a [u8]),
    /// A `PPI::Token::HereDoc`.
    HereDoc {
        /// The token's `content`, e.g. `<<"END"`.
        content: &'a [u8],
        /// The lines of `heredoc()` joined together.
        body: &'a [u8],
        /// `terminator()`, empty where PPI returns `undef`.
        terminator: &'a [u8],
    },
}

/// The class of a parsed token: the `PPIx::QuoteLike::Token::*` classes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Class {
    /// `\U`, `\L`, `\u`, `\l`, `\Q`, `\E`, `\F`.
    Control,
    /// An opening or closing delimiter.
    Delimiter,
    /// An interpolated variable or expression.
    Interpolation,
    /// Literal text.
    String,
    /// The `q`, `qq`, `qx`, `<<` or `~` in front of the delimiters.
    Structure,
    /// Something the tokenizer could not make sense of.
    Unknown,
    /// White space.
    Whitespace,
}

impl Class {
    /// The class name without its `PPIx::QuoteLike::Token::` prefix.
    #[cfg(test)]
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Control => "Control",
            Self::Delimiter => "Delimiter",
            Self::Interpolation => "Interpolation",
            Self::String => "String",
            Self::Structure => "Structure",
            Self::Unknown => "Unknown",
            Self::Whitespace => "Whitespace",
        }
    }
}

/// One element of the parse.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Token {
    /// The token's class.
    pub class: Class,
    /// The token's `content`.
    pub content: Vec<u8>,
    /// The token's `error`, for an `Unknown` token.
    pub error: Option<Vec<u8>>,
}

impl Token {
    /// A token without an error.
    #[must_use]
    pub const fn new(class: Class, content: Vec<u8>) -> Self {
        Self {
            class,
            content,
            error: None,
        }
    }

    /// A token with an `error` attribute.
    #[must_use]
    pub fn with_error(class: Class, content: Vec<u8>, error: &[u8]) -> Self {
        Self {
            class,
            content,
            error: Some(error.to_vec()),
        }
    }
}

/// A parsed string: the `PPIx::QuoteLike` object.
#[derive(Clone, Debug)]
pub struct QuoteLike {
    /// `elements()`: the type, start, children and finish tokens in order.
    tokens: Vec<Token>,
    /// `interpolates()`.
    interpolates: bool,
}

impl QuoteLike {
    /// `interpolates`: whether the string is double-quotish. (`variables`
    /// returns nothing when this is false.)
    #[must_use]
    pub const fn interpolates(&self) -> bool {
        self.interpolates
    }

    /// `failures`: the number of `Unknown` tokens.
    #[cfg(test)]
    #[must_use]
    pub fn failures(&self) -> usize {
        self.tokens
            .iter()
            .filter(|t| t.class == Class::Unknown)
            .count()
    }

    /// `elements`: every token of the parse, in order.
    #[cfg(test)]
    #[must_use]
    pub fn tokens(&self) -> &[Token] {
        &self.tokens
    }

    /// For each `PPIx::QuoteLike::Token::Interpolation` in order: the string
    /// its `ppi()` hands to `PPI::Document->new`, without the `#line` and
    /// padding added when the object has a location.
    #[must_use]
    pub fn interpolation_ppi_sources(&self) -> Vec<Vec<u8>> {
        self.tokens
            .iter()
            .filter(|t| t.class == Class::Interpolation)
            .map(|t| normalize_interpolation_for_ppi(&t.content))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{Source, parse};

    /// The normalized sources of the interpolations of a string.
    fn sources(s: &[u8]) -> Vec<String> {
        parse(Source::Content(s))
            .interpolation_ppi_sources()
            .iter()
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect()
    }

    #[test]
    fn plain_variables() {
        assert_eq!(sources(br#""a $x b @y""#), ["$x", "@y"]);
    }

    #[test]
    fn braced_forms_are_normalized() {
        assert_eq!(
            sources(br#""${x} @{[ f($a) ]} ${\ ( g() ) }""#),
            ["$x", "f($a)", "g()"]
        );
    }

    #[test]
    fn subscripts_and_postfix_dereference() {
        assert_eq!(
            sources(br#""$x->[0]{k} $r->@* $#x""#),
            ["$x->[0]{k}", "$r->@*", "$#x"]
        );
    }

    #[test]
    fn single_quoted_strings_do_not_interpolate() {
        assert!(!parse(Source::Content(b"'$x'")).interpolates());
    }

    #[test]
    fn here_document_parts_are_joined() {
        let q = parse(Source::HereDoc {
            content: b"<<\"END\"",
            body: b"a $x\n",
            terminator: b"END",
        });
        assert_eq!(q.interpolation_ppi_sources(), vec![b"$x".to_vec()]);
    }

    #[test]
    fn unrecognized_start_is_one_failure() {
        let q = parse(Source::Content(b"abc"));
        assert_eq!((q.interpolates(), q.failures()), (false, 1));
    }
}
