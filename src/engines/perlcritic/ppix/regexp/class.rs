//! The `PPIx::Regexp` class hierarchy and its `@ISA`.

/// Every `PPIx::Regexp` class a node can have, concrete or abstract.
///
/// The names follow the Perl packages: `PPIx::Regexp::Token::Literal` is
/// `TokenLiteral`, `PPIx::Regexp::Structure::Capture` is `StructureCapture`,
/// and so on. `Regexp` is `PPIx::Regexp` itself, the root.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum Class {
    /// `PPIx::Regexp::Element`, the base of everything.
    Element,
    /// `PPIx::Regexp::Node`, a container.
    Node,
    /// `PPIx::Regexp`, the root.
    Regexp,
    /// `PPIx::Regexp::Node::Range`: the `a-z` of a character class.
    NodeRange,
    /// `PPIx::Regexp::Node::Unknown`.
    NodeUnknown,
    /// `PPIx::Regexp::Structure`: anything with a start and a finish.
    Structure,
    /// `PPIx::Regexp::Structure::Assertion`.
    StructureAssertion,
    /// `PPIx::Regexp::Structure::Atomic_Script_Run`.
    StructureAtomicScriptRun,
    /// `PPIx::Regexp::Structure::BranchReset`.
    StructureBranchReset,
    /// `PPIx::Regexp::Structure::Capture`.
    StructureCapture,
    /// `PPIx::Regexp::Structure::CharClass`.
    StructureCharSet,
    /// `PPIx::Regexp::Structure::Code`.
    StructureCode,
    /// `PPIx::Regexp::Structure::Main`, the base of the regexp and the
    /// replacement.
    StructureMain,
    /// `PPIx::Regexp::Structure::Modifier`.
    StructureModifier,
    /// `PPIx::Regexp::Structure::NamedCapture`.
    StructureNamedCapture,
    /// `PPIx::Regexp::Structure::Quantifier`: `{3,5}`.
    StructureQuantifier,
    /// `PPIx::Regexp::Structure::Regexp`: the pattern part.
    StructureRegexp,
    /// `PPIx::Regexp::Structure::RegexSet`: `(?[ ... ])`.
    StructureRegexSet,
    /// `PPIx::Regexp::Structure::Replacement`: the replacement of `s///`.
    StructureReplacement,
    /// `PPIx::Regexp::Structure::Script_Run`.
    StructureScriptRun,
    /// `PPIx::Regexp::Structure::Subexpression`.
    StructureSubexpression,
    /// `PPIx::Regexp::Structure::Switch`: `(?(cond)yes|no)`.
    StructureSwitch,
    /// `PPIx::Regexp::Structure::Unknown`.
    StructureUnknown,
    /// `PPIx::Regexp::Token`, the base of the leaves.
    Token,
    /// `PPIx::Regexp::Token::Assertion`.
    TokenAssertion,
    /// `PPIx::Regexp::Token::Backreference`.
    TokenBackreference,
    /// `PPIx::Regexp::Token::Backtrack`: `(*VERB)`.
    TokenBacktrack,
    /// `PPIx::Regexp::Token::CharClass`.
    TokenCharSet,
    /// `PPIx::Regexp::Token::CharClass::POSIX`.
    TokenCharClassPosix,
    /// `PPIx::Regexp::Token::CharClass::POSIX::Unknown`.
    TokenCharClassPosixUnknown,
    /// `PPIx::Regexp::Token::CharClass::Simple`.
    TokenCharClassSimple,
    /// `PPIx::Regexp::Token::Code`.
    TokenCode,
    /// `PPIx::Regexp::Token::Comment`.
    TokenComment,
    /// `PPIx::Regexp::Token::Condition`.
    TokenCondition,
    /// `PPIx::Regexp::Token::Control`.
    TokenControl,
    /// `PPIx::Regexp::Token::Delimiter`.
    TokenDelimiter,
    /// `PPIx::Regexp::Token::Greediness`.
    TokenGreediness,
    /// `PPIx::Regexp::Token::GroupType`.
    TokenGroupType,
    /// `PPIx::Regexp::Token::GroupType::Assertion`.
    TokenGroupTypeAssertion,
    /// `PPIx::Regexp::Token::GroupType::Atomic_Script_Run`.
    TokenGroupTypeAtomicScriptRun,
    /// `PPIx::Regexp::Token::GroupType::BranchReset`.
    TokenGroupTypeBranchReset,
    /// `PPIx::Regexp::Token::GroupType::Code`.
    TokenGroupTypeCode,
    /// `PPIx::Regexp::Token::GroupType::Modifier`.
    TokenGroupTypeModifier,
    /// `PPIx::Regexp::Token::GroupType::NamedCapture`.
    TokenGroupTypeNamedCapture,
    /// `PPIx::Regexp::Token::GroupType::Script_Run`.
    TokenGroupTypeScriptRun,
    /// `PPIx::Regexp::Token::GroupType::Subexpression`.
    TokenGroupTypeSubexpression,
    /// `PPIx::Regexp::Token::GroupType::Switch`.
    TokenGroupTypeSwitch,
    /// `PPIx::Regexp::Token::Interpolation`.
    TokenInterpolation,
    /// `PPIx::Regexp::Token::Literal`.
    TokenLiteral,
    /// `PPIx::Regexp::Token::Modifier`.
    TokenModifier,
    /// `PPIx::Regexp::Token::NoOp`.
    TokenNoOp,
    /// `PPIx::Regexp::Token::Operator`.
    TokenOperator,
    /// `PPIx::Regexp::Token::Quantifier`.
    TokenQuantifier,
    /// `PPIx::Regexp::Token::Recursion`.
    TokenRecursion,
    /// `PPIx::Regexp::Token::Reference`, the base of the three kinds of
    /// reference to a capture group.
    TokenReference,
    /// `PPIx::Regexp::Token::Structure`: brackets and the like.
    TokenStructure,
    /// `PPIx::Regexp::Token::Unknown`: what the tokenizer could not parse.
    TokenUnknown,
    /// `PPIx::Regexp::Token::Unmatched`.
    TokenUnmatched,
    /// `PPIx::Regexp::Token::Whitespace`.
    TokenWhitespace,
}

impl Class {
    /// The classes `@ISA` names (more than one only for
    /// `Token::GroupType::Modifier`).
    const fn parents(self) -> &'static [Self] {
        use Class::{
            Element, Node, NodeRange, NodeUnknown, Regexp, Structure, StructureAssertion,
            StructureAtomicScriptRun, StructureBranchReset, StructureCapture, StructureCharSet,
            StructureCode, StructureMain, StructureModifier, StructureNamedCapture,
            StructureQuantifier, StructureRegexSet, StructureRegexp, StructureReplacement,
            StructureScriptRun, StructureSubexpression, StructureSwitch, StructureUnknown, Token,
            TokenAssertion, TokenBackreference, TokenBacktrack, TokenCharClassPosix,
            TokenCharClassPosixUnknown, TokenCharClassSimple, TokenCharSet, TokenCode,
            TokenComment, TokenCondition, TokenControl, TokenDelimiter, TokenGreediness,
            TokenGroupType, TokenGroupTypeAssertion, TokenGroupTypeAtomicScriptRun,
            TokenGroupTypeBranchReset, TokenGroupTypeCode, TokenGroupTypeModifier,
            TokenGroupTypeNamedCapture, TokenGroupTypeScriptRun, TokenGroupTypeSubexpression,
            TokenGroupTypeSwitch, TokenInterpolation, TokenLiteral, TokenModifier, TokenNoOp,
            TokenOperator, TokenQuantifier, TokenRecursion, TokenReference, TokenStructure,
            TokenUnknown, TokenUnmatched, TokenWhitespace,
        };
        match self {
            Element => &[],
            Node | Token => &[Element],
            Regexp | NodeRange | NodeUnknown | Structure => &[Node],
            StructureAssertion
            | StructureAtomicScriptRun
            | StructureBranchReset
            | StructureCapture
            | StructureCharSet
            | StructureCode
            | StructureMain
            | StructureModifier
            | StructureQuantifier
            | StructureRegexSet
            | StructureScriptRun
            | StructureSubexpression
            | StructureSwitch
            | StructureUnknown => &[Structure],
            StructureNamedCapture => &[StructureCapture],
            StructureRegexp | StructureReplacement => &[StructureMain],
            TokenAssertion | TokenBacktrack | TokenCharSet | TokenCode | TokenComment
            | TokenControl | TokenGreediness | TokenGroupType | TokenLiteral | TokenModifier
            | TokenNoOp | TokenOperator | TokenQuantifier | TokenReference | TokenStructure
            | TokenUnknown | TokenUnmatched => &[Token],
            TokenBackreference | TokenCondition | TokenRecursion => &[TokenReference],
            TokenCharClassPosix | TokenCharClassSimple => &[TokenCharSet],
            TokenCharClassPosixUnknown => &[TokenCharClassPosix],
            TokenDelimiter => &[TokenStructure],
            TokenGroupTypeAssertion
            | TokenGroupTypeAtomicScriptRun
            | TokenGroupTypeBranchReset
            | TokenGroupTypeCode
            | TokenGroupTypeNamedCapture
            | TokenGroupTypeScriptRun
            | TokenGroupTypeSubexpression
            | TokenGroupTypeSwitch => &[TokenGroupType],
            TokenGroupTypeModifier => &[TokenModifier, TokenGroupType],
            TokenInterpolation => &[TokenCode],
            TokenWhitespace => &[TokenNoOp],
        }
    }

    /// Perl's `->isa`: whether `self` is `other` or inherits from it.
    #[must_use]
    pub fn isa(self, other: Self) -> bool {
        self == other || self.parents().iter().any(|p| p.isa(other))
    }

    /// The Perl package name, `PPIx::Regexp::Token::Literal` for
    /// `TokenLiteral`.
    #[must_use]
    #[cfg(test)]
    pub const fn perl_name(self) -> &'static str {
        use Class::{
            Element, Node, NodeRange, NodeUnknown, Regexp, Structure, StructureAssertion,
            StructureAtomicScriptRun, StructureBranchReset, StructureCapture, StructureCharSet,
            StructureCode, StructureMain, StructureModifier, StructureNamedCapture,
            StructureQuantifier, StructureRegexSet, StructureRegexp, StructureReplacement,
            StructureScriptRun, StructureSubexpression, StructureSwitch, StructureUnknown, Token,
            TokenAssertion, TokenBackreference, TokenBacktrack, TokenCharClassPosix,
            TokenCharClassPosixUnknown, TokenCharClassSimple, TokenCharSet, TokenCode,
            TokenComment, TokenCondition, TokenControl, TokenDelimiter, TokenGreediness,
            TokenGroupType, TokenGroupTypeAssertion, TokenGroupTypeAtomicScriptRun,
            TokenGroupTypeBranchReset, TokenGroupTypeCode, TokenGroupTypeModifier,
            TokenGroupTypeNamedCapture, TokenGroupTypeScriptRun, TokenGroupTypeSubexpression,
            TokenGroupTypeSwitch, TokenInterpolation, TokenLiteral, TokenModifier, TokenNoOp,
            TokenOperator, TokenQuantifier, TokenRecursion, TokenReference, TokenStructure,
            TokenUnknown, TokenUnmatched, TokenWhitespace,
        };
        match self {
            Element => "PPIx::Regexp::Element",
            Node => "PPIx::Regexp::Node",
            Regexp => "PPIx::Regexp",
            NodeRange => "PPIx::Regexp::Node::Range",
            NodeUnknown => "PPIx::Regexp::Node::Unknown",
            Structure => "PPIx::Regexp::Structure",
            StructureAssertion => "PPIx::Regexp::Structure::Assertion",
            StructureAtomicScriptRun => "PPIx::Regexp::Structure::Atomic_Script_Run",
            StructureBranchReset => "PPIx::Regexp::Structure::BranchReset",
            StructureCapture => "PPIx::Regexp::Structure::Capture",
            StructureCharSet => "PPIx::Regexp::Structure::CharClass",
            StructureCode => "PPIx::Regexp::Structure::Code",
            StructureMain => "PPIx::Regexp::Structure::Main",
            StructureModifier => "PPIx::Regexp::Structure::Modifier",
            StructureNamedCapture => "PPIx::Regexp::Structure::NamedCapture",
            StructureQuantifier => "PPIx::Regexp::Structure::Quantifier",
            StructureRegexp => "PPIx::Regexp::Structure::Regexp",
            StructureRegexSet => "PPIx::Regexp::Structure::RegexSet",
            StructureReplacement => "PPIx::Regexp::Structure::Replacement",
            StructureScriptRun => "PPIx::Regexp::Structure::Script_Run",
            StructureSubexpression => "PPIx::Regexp::Structure::Subexpression",
            StructureSwitch => "PPIx::Regexp::Structure::Switch",
            StructureUnknown => "PPIx::Regexp::Structure::Unknown",
            Token => "PPIx::Regexp::Token",
            TokenAssertion => "PPIx::Regexp::Token::Assertion",
            TokenBackreference => "PPIx::Regexp::Token::Backreference",
            TokenBacktrack => "PPIx::Regexp::Token::Backtrack",
            TokenCharSet => "PPIx::Regexp::Token::CharClass",
            TokenCharClassPosix => "PPIx::Regexp::Token::CharClass::POSIX",
            TokenCharClassPosixUnknown => "PPIx::Regexp::Token::CharClass::POSIX::Unknown",
            TokenCharClassSimple => "PPIx::Regexp::Token::CharClass::Simple",
            TokenCode => "PPIx::Regexp::Token::Code",
            TokenComment => "PPIx::Regexp::Token::Comment",
            TokenCondition => "PPIx::Regexp::Token::Condition",
            TokenControl => "PPIx::Regexp::Token::Control",
            TokenDelimiter => "PPIx::Regexp::Token::Delimiter",
            TokenGreediness => "PPIx::Regexp::Token::Greediness",
            TokenGroupType => "PPIx::Regexp::Token::GroupType",
            TokenGroupTypeAssertion => "PPIx::Regexp::Token::GroupType::Assertion",
            TokenGroupTypeAtomicScriptRun => "PPIx::Regexp::Token::GroupType::Atomic_Script_Run",
            TokenGroupTypeBranchReset => "PPIx::Regexp::Token::GroupType::BranchReset",
            TokenGroupTypeCode => "PPIx::Regexp::Token::GroupType::Code",
            TokenGroupTypeModifier => "PPIx::Regexp::Token::GroupType::Modifier",
            TokenGroupTypeNamedCapture => "PPIx::Regexp::Token::GroupType::NamedCapture",
            TokenGroupTypeScriptRun => "PPIx::Regexp::Token::GroupType::Script_Run",
            TokenGroupTypeSubexpression => "PPIx::Regexp::Token::GroupType::Subexpression",
            TokenGroupTypeSwitch => "PPIx::Regexp::Token::GroupType::Switch",
            TokenInterpolation => "PPIx::Regexp::Token::Interpolation",
            TokenLiteral => "PPIx::Regexp::Token::Literal",
            TokenModifier => "PPIx::Regexp::Token::Modifier",
            TokenNoOp => "PPIx::Regexp::Token::NoOp",
            TokenOperator => "PPIx::Regexp::Token::Operator",
            TokenQuantifier => "PPIx::Regexp::Token::Quantifier",
            TokenRecursion => "PPIx::Regexp::Token::Recursion",
            TokenReference => "PPIx::Regexp::Token::Reference",
            TokenStructure => "PPIx::Regexp::Token::Structure",
            TokenUnknown => "PPIx::Regexp::Token::Unknown",
            TokenUnmatched => "PPIx::Regexp::Token::Unmatched",
            TokenWhitespace => "PPIx::Regexp::Token::Whitespace",
        }
    }

    /// `significant`: false only for whitespace and comments (the `NoOp`
    /// family and `Token::Comment`).
    #[must_use]
    pub fn significant(self) -> bool {
        !(self.isa(Self::TokenNoOp) || self == Self::TokenComment)
    }
}
