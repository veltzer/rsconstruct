//! The policies of `Perl::Critic` 1.156 that are ported: the 22 of severity 5
//! (the core policies a default profile enables) and the 28 of severity 4.
//! Each is ported from its module.

use std::collections::{HashMap, HashSet};

use super::document::CriticDoc;
use super::severity3;
use super::ppi::version::Version;
use super::ppi::{Class, DOCUMENT, Doc, Id, is_space, is_word, parse};
use super::utils::{
    Arg, Fatal, Node, first_arg, is_function_call, is_hash_key, is_method_call, is_perl_bareword,
    is_perl_builtin, is_perl_builtin_with_multiple_arguments,
    is_perl_builtin_with_zero_and_or_one_arguments, is_perl_global, parse_arg_list,
};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Policy {
    ProhibitSleepViaSelect,
    ProhibitStringyEval,
    RequireGlobFunction,
    ProhibitOneArgBless,
    ProhibitMutatingListFunctions,
    ProhibitBarewordDirHandles,
    ProhibitBarewordFileHandles,
    ProhibitInteractiveTest,
    ProhibitTwoArgOpen,
    RequireEncodingWithUtf8Layer,
    ProhibitEvilModules,
    RequireBarewordIncludes,
    RequireFilenameMatchesPackage,
    ProhibitExplicitReturnUndef,
    ProhibitNestedSubs,
    ProhibitReturnSort,
    ProhibitSubroutinePrototypes,
    ProhibitNoStrict,
    RequireUseStrict,
    ProhibitLeadingZeros,
    ProhibitConditionalDeclarations,
    RequireLexicalLoopIterators,
    // Severity 4.
    ProhibitExplicitStdin,
    ProhibitMultiplePackages,
    ProhibitConstantPragma,
    RequireBlockGrep,
    RequireBlockMap,
    ProhibitLabelsWithSpecialBlockNames,
    ProhibitOneArgSelect,
    ProhibitYadaOperator,
    ProhibitReadlineInForLoop,
    RequireEndWithOne,
    RequireUseWarnings,
    ProhibitNoWarnings,
    RequireExplicitPackage,
    ProhibitUnreachableCode,
    ProhibitBuiltinHomonyms,
    ProhibitIndirectSyntax,
    ProhibitProlongedStrictureOverride,
    ProhibitAugmentedAssignmentInDeclaration,
    ProhibitMixedBooleanOperators,
    ProhibitMatchVars,
    RequireNegativeIndices,
    RequireLocalizedPunctuationVars,
    ProhibitAutomaticExportation,
    RequireFinalReturn,
    ProhibitCommaSeparatedStatements,
    RequireBriefOpen,
    RequireArgUnpacking,
    RequireConsistentNewlines,
    // Severity 3.
    ProhibitImplicitNewlines,
    ProhibitFormats,
    ProhibitUniversalCan,
    ProhibitUniversalIsa,
    ProhibitVoidGrep,
    ProhibitVoidMap,
    ProhibitAutoloading,
    ProhibitExplicitIsa,
    ProtectPrivateVars,
    RequireQuotedHeredocTerminator,
    ProhibitJoinedReadline,
    ProhibitUnrestrictedNoCritic,
    ProhibitSpecialLiteralHeredocTerminator,
    RequireInitializationForLocalVars,
    ProhibitVersionStrings,
    RequireCheckedOpen,
    RequireSimpleSortBlock,
    ProhibitBacktickOperators,
    ProhibitLvalueSubstr,
    ProhibitShiftRef,
    ProhibitExcessMainComplexity,
    ProhibitExcessComplexity,
    ProhibitCascadingIfElse,
    ProhibitDeepNests,
    ProhibitComplexMappings,
    ProhibitHardTabs,
    ProhibitReusedNames,
    RequireTestLabels,
    ProhibitConditionalUseStatements,
    ProhibitAmbiguousNames,
    ProhibitPackageVars,
    ProhibitNegativeExpressionsInUnlessAndUntilConditions,
    ProhibitManyArgs,
    ProhibitMismatchedOperators,
    ProhibitComplexVersion,
    ProtectPrivateSubs,
    ProhibitQuotesAsQuotelikeOperatorDelimiters,
    RequireCarping,
    RequireCheckingReturnValueOfEval,
}

/// `$EXPL`: a text, or pages of Perl Best Practices.
#[derive(Clone, Copy, Debug)]
pub enum Explanation {
    Text(&'static str),
    Pages(&'static [u32]),
}

impl Explanation {
    /// `Violation::explanation`.
    pub fn render(self) -> String {
        match self {
            Self::Text(text) => text.to_string(),
            Self::Pages(pages) => {
                let word = if pages.len() > 1 { "pages" } else { "page" };
                let list: Vec<String> = pages.iter().map(u32::to_string).collect();
                format!("See {word} {} of PBP", list.join(","))
            }
        }
    }
}

impl Policy {
    pub const ALL: [Self; 89] = [
        Self::ProhibitSleepViaSelect,
        Self::ProhibitStringyEval,
        Self::RequireGlobFunction,
        Self::ProhibitOneArgBless,
        Self::ProhibitMutatingListFunctions,
        Self::ProhibitBarewordDirHandles,
        Self::ProhibitBarewordFileHandles,
        Self::ProhibitInteractiveTest,
        Self::ProhibitTwoArgOpen,
        Self::RequireEncodingWithUtf8Layer,
        Self::ProhibitEvilModules,
        Self::RequireBarewordIncludes,
        Self::RequireFilenameMatchesPackage,
        Self::ProhibitExplicitReturnUndef,
        Self::ProhibitNestedSubs,
        Self::ProhibitReturnSort,
        Self::ProhibitSubroutinePrototypes,
        Self::ProhibitNoStrict,
        Self::RequireUseStrict,
        Self::ProhibitLeadingZeros,
        Self::ProhibitConditionalDeclarations,
        Self::RequireLexicalLoopIterators,
        Self::ProhibitExplicitStdin,
        Self::ProhibitMultiplePackages,
        Self::ProhibitConstantPragma,
        Self::RequireBlockGrep,
        Self::RequireBlockMap,
        Self::ProhibitLabelsWithSpecialBlockNames,
        Self::ProhibitOneArgSelect,
        Self::ProhibitYadaOperator,
        Self::ProhibitReadlineInForLoop,
        Self::RequireEndWithOne,
        Self::RequireUseWarnings,
        Self::ProhibitNoWarnings,
        Self::RequireExplicitPackage,
        Self::ProhibitUnreachableCode,
        Self::ProhibitBuiltinHomonyms,
        Self::ProhibitIndirectSyntax,
        Self::ProhibitProlongedStrictureOverride,
        Self::ProhibitAugmentedAssignmentInDeclaration,
        Self::ProhibitMixedBooleanOperators,
        Self::ProhibitMatchVars,
        Self::RequireNegativeIndices,
        Self::RequireLocalizedPunctuationVars,
        Self::ProhibitAutomaticExportation,
        Self::RequireFinalReturn,
        Self::ProhibitCommaSeparatedStatements,
        Self::RequireBriefOpen,
        Self::RequireArgUnpacking,
        Self::RequireConsistentNewlines,
        Self::ProhibitImplicitNewlines,
        Self::ProhibitFormats,
        Self::ProhibitUniversalCan,
        Self::ProhibitUniversalIsa,
        Self::ProhibitVoidGrep,
        Self::ProhibitVoidMap,
        Self::ProhibitAutoloading,
        Self::ProhibitExplicitIsa,
        Self::ProtectPrivateVars,
        Self::RequireQuotedHeredocTerminator,
        Self::ProhibitJoinedReadline,
        Self::ProhibitUnrestrictedNoCritic,
        Self::ProhibitSpecialLiteralHeredocTerminator,
        Self::RequireInitializationForLocalVars,
        Self::ProhibitVersionStrings,
        Self::RequireCheckedOpen,
        Self::RequireSimpleSortBlock,
        Self::ProhibitBacktickOperators,
        Self::ProhibitLvalueSubstr,
        Self::ProhibitShiftRef,
        Self::ProhibitExcessMainComplexity,
        Self::ProhibitExcessComplexity,
        Self::ProhibitCascadingIfElse,
        Self::ProhibitDeepNests,
        Self::ProhibitComplexMappings,
        Self::ProhibitHardTabs,
        Self::ProhibitReusedNames,
        Self::RequireTestLabels,
        Self::ProhibitConditionalUseStatements,
        Self::ProhibitAmbiguousNames,
        Self::ProhibitPackageVars,
        Self::ProhibitNegativeExpressionsInUnlessAndUntilConditions,
        Self::ProhibitManyArgs,
        Self::ProhibitMismatchedOperators,
        Self::ProhibitComplexVersion,
        Self::ProtectPrivateSubs,
        Self::ProhibitQuotesAsQuotelikeOperatorDelimiters,
        Self::RequireCarping,
        Self::RequireCheckingReturnValueOfEval,
    ];

    /// The name without `Perl::Critic::Policy::` (`%p`).
    pub const fn short_name(self) -> &'static str {
        match self {
            Self::ProhibitSleepViaSelect => "BuiltinFunctions::ProhibitSleepViaSelect",
            Self::ProhibitStringyEval => "BuiltinFunctions::ProhibitStringyEval",
            Self::RequireGlobFunction => "BuiltinFunctions::RequireGlobFunction",
            Self::ProhibitOneArgBless => "ClassHierarchies::ProhibitOneArgBless",
            Self::ProhibitMutatingListFunctions => {
                "ControlStructures::ProhibitMutatingListFunctions"
            }
            Self::ProhibitBarewordDirHandles => "InputOutput::ProhibitBarewordDirHandles",
            Self::ProhibitBarewordFileHandles => "InputOutput::ProhibitBarewordFileHandles",
            Self::ProhibitInteractiveTest => "InputOutput::ProhibitInteractiveTest",
            Self::ProhibitTwoArgOpen => "InputOutput::ProhibitTwoArgOpen",
            Self::RequireEncodingWithUtf8Layer => "InputOutput::RequireEncodingWithUTF8Layer",
            Self::ProhibitEvilModules => "Modules::ProhibitEvilModules",
            Self::RequireBarewordIncludes => "Modules::RequireBarewordIncludes",
            Self::RequireFilenameMatchesPackage => "Modules::RequireFilenameMatchesPackage",
            Self::ProhibitExplicitReturnUndef => "Subroutines::ProhibitExplicitReturnUndef",
            Self::ProhibitNestedSubs => "Subroutines::ProhibitNestedSubs",
            Self::ProhibitReturnSort => "Subroutines::ProhibitReturnSort",
            Self::ProhibitSubroutinePrototypes => "Subroutines::ProhibitSubroutinePrototypes",
            Self::ProhibitNoStrict => "TestingAndDebugging::ProhibitNoStrict",
            Self::RequireUseStrict => "TestingAndDebugging::RequireUseStrict",
            Self::ProhibitLeadingZeros => "ValuesAndExpressions::ProhibitLeadingZeros",
            Self::ProhibitConditionalDeclarations => "Variables::ProhibitConditionalDeclarations",
            Self::RequireLexicalLoopIterators => "Variables::RequireLexicalLoopIterators",
            Self::ProhibitExplicitStdin => "InputOutput::ProhibitExplicitStdin",
            Self::ProhibitMultiplePackages => "Modules::ProhibitMultiplePackages",
            Self::ProhibitConstantPragma => "ValuesAndExpressions::ProhibitConstantPragma",
            Self::RequireBlockGrep => "BuiltinFunctions::RequireBlockGrep",
            Self::RequireBlockMap => "BuiltinFunctions::RequireBlockMap",
            Self::ProhibitLabelsWithSpecialBlockNames => {
                "ControlStructures::ProhibitLabelsWithSpecialBlockNames"
            }
            Self::ProhibitOneArgSelect => "InputOutput::ProhibitOneArgSelect",
            Self::ProhibitYadaOperator => "ControlStructures::ProhibitYadaOperator",
            Self::ProhibitReadlineInForLoop => "InputOutput::ProhibitReadlineInForLoop",
            Self::RequireEndWithOne => "Modules::RequireEndWithOne",
            Self::RequireUseWarnings => "TestingAndDebugging::RequireUseWarnings",
            Self::ProhibitNoWarnings => "TestingAndDebugging::ProhibitNoWarnings",
            Self::RequireExplicitPackage => "Modules::RequireExplicitPackage",
            Self::ProhibitUnreachableCode => "ControlStructures::ProhibitUnreachableCode",
            Self::ProhibitBuiltinHomonyms => "Subroutines::ProhibitBuiltinHomonyms",
            Self::ProhibitIndirectSyntax => "Objects::ProhibitIndirectSyntax",
            Self::ProhibitProlongedStrictureOverride => {
                "TestingAndDebugging::ProhibitProlongedStrictureOverride"
            }
            Self::ProhibitAugmentedAssignmentInDeclaration => {
                "Variables::ProhibitAugmentedAssignmentInDeclaration"
            }
            Self::ProhibitMixedBooleanOperators => {
                "ValuesAndExpressions::ProhibitMixedBooleanOperators"
            }
            Self::ProhibitMatchVars => "Variables::ProhibitMatchVars",
            Self::RequireNegativeIndices => "Variables::RequireNegativeIndices",
            Self::RequireLocalizedPunctuationVars => "Variables::RequireLocalizedPunctuationVars",
            Self::ProhibitAutomaticExportation => "Modules::ProhibitAutomaticExportation",
            Self::RequireFinalReturn => "Subroutines::RequireFinalReturn",
            Self::ProhibitCommaSeparatedStatements => {
                "ValuesAndExpressions::ProhibitCommaSeparatedStatements"
            }
            Self::RequireBriefOpen => "InputOutput::RequireBriefOpen",
            Self::RequireArgUnpacking => "Subroutines::RequireArgUnpacking",
            Self::RequireConsistentNewlines => "CodeLayout::RequireConsistentNewlines",
            Self::ProhibitImplicitNewlines => "ValuesAndExpressions::ProhibitImplicitNewlines",
            Self::ProhibitFormats => "Miscellanea::ProhibitFormats",
            Self::ProhibitUniversalCan => "BuiltinFunctions::ProhibitUniversalCan",
            Self::ProhibitUniversalIsa => "BuiltinFunctions::ProhibitUniversalIsa",
            Self::ProhibitVoidGrep => "BuiltinFunctions::ProhibitVoidGrep",
            Self::ProhibitVoidMap => "BuiltinFunctions::ProhibitVoidMap",
            Self::ProhibitAutoloading => "ClassHierarchies::ProhibitAutoloading",
            Self::ProhibitExplicitIsa => "ClassHierarchies::ProhibitExplicitISA",
            Self::ProtectPrivateVars => "Variables::ProtectPrivateVars",
            Self::RequireQuotedHeredocTerminator => "ValuesAndExpressions::RequireQuotedHeredocTerminator",
            Self::ProhibitJoinedReadline => "InputOutput::ProhibitJoinedReadline",
            Self::ProhibitUnrestrictedNoCritic => "Miscellanea::ProhibitUnrestrictedNoCritic",
            Self::ProhibitSpecialLiteralHeredocTerminator => "ValuesAndExpressions::ProhibitSpecialLiteralHeredocTerminator",
            Self::RequireInitializationForLocalVars => "Variables::RequireInitializationForLocalVars",
            Self::ProhibitVersionStrings => "ValuesAndExpressions::ProhibitVersionStrings",
            Self::RequireCheckedOpen => "InputOutput::RequireCheckedOpen",
            Self::RequireSimpleSortBlock => "BuiltinFunctions::RequireSimpleSortBlock",
            Self::ProhibitBacktickOperators => "InputOutput::ProhibitBacktickOperators",
            Self::ProhibitLvalueSubstr => "BuiltinFunctions::ProhibitLvalueSubstr",
            Self::ProhibitShiftRef => "BuiltinFunctions::ProhibitShiftRef",
            Self::ProhibitExcessMainComplexity => "Modules::ProhibitExcessMainComplexity",
            Self::ProhibitExcessComplexity => "Subroutines::ProhibitExcessComplexity",
            Self::ProhibitCascadingIfElse => "ControlStructures::ProhibitCascadingIfElse",
            Self::ProhibitDeepNests => "ControlStructures::ProhibitDeepNests",
            Self::ProhibitComplexMappings => "BuiltinFunctions::ProhibitComplexMappings",
            Self::ProhibitHardTabs => "CodeLayout::ProhibitHardTabs",
            Self::ProhibitReusedNames => "Variables::ProhibitReusedNames",
            Self::RequireTestLabels => "TestingAndDebugging::RequireTestLabels",
            Self::ProhibitConditionalUseStatements => "Modules::ProhibitConditionalUseStatements",
            Self::ProhibitAmbiguousNames => "NamingConventions::ProhibitAmbiguousNames",
            Self::ProhibitPackageVars => "Variables::ProhibitPackageVars",
            Self::ProhibitNegativeExpressionsInUnlessAndUntilConditions => {
                "ControlStructures::ProhibitNegativeExpressionsInUnlessAndUntilConditions"
            }
            Self::ProhibitManyArgs => "Subroutines::ProhibitManyArgs",
            Self::ProhibitMismatchedOperators => "ValuesAndExpressions::ProhibitMismatchedOperators",
            Self::ProhibitComplexVersion => "ValuesAndExpressions::ProhibitComplexVersion",
            Self::ProtectPrivateSubs => "Subroutines::ProtectPrivateSubs",
            Self::ProhibitQuotesAsQuotelikeOperatorDelimiters => {
                "ValuesAndExpressions::ProhibitQuotesAsQuotelikeOperatorDelimiters"
            }
            Self::RequireCarping => "ErrorHandling::RequireCarping",
            Self::RequireCheckingReturnValueOfEval => "ErrorHandling::RequireCheckingReturnValueOfEval",
        }
    }

    pub fn long_name(self) -> String {
        format!("Perl::Critic::Policy::{}", self.short_name())
    }

    pub fn from_short_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.short_name() == name)
    }

    /// `applies_to`.
    const fn applies_to(self) -> Class {
        match self {
            Self::RequireGlobFunction | Self::ProhibitExplicitStdin => Class::QuoteLikeReadline,
            Self::ProhibitImplicitNewlines => Class::Quote,
            Self::ProhibitAutoloading | Self::ProhibitExcessComplexity | Self::ProhibitManyArgs => {
                Class::StatementSub
            }
            Self::ProhibitConditionalUseStatements => Class::StatementInclude,
            Self::ProhibitMismatchedOperators => Class::Operator,
            Self::ProhibitComplexVersion => Class::Symbol,
            // And seven more: see `elements`.
            Self::ProhibitQuotesAsQuotelikeOperatorDelimiters => Class::QuoteInterpolate,
            // And `PPI::Statement::Variable`: see `elements`.
            Self::ProhibitAmbiguousNames => Class::StatementSub,
            // And `PPI::Statement::Variable` and `PPI::Statement::Include`.
            Self::ProhibitPackageVars => Class::Symbol,
            Self::ProhibitExcessMainComplexity => Class::Document,
            Self::ProhibitCascadingIfElse | Self::ProhibitDeepNests => Class::StatementCompound,
            Self::ProhibitHardTabs => Class::Token,
            Self::ProhibitReusedNames => Class::StatementVariable,
            Self::ProhibitExplicitIsa | Self::ProtectPrivateVars => Class::Symbol,
            Self::RequireQuotedHeredocTerminator | Self::ProhibitSpecialLiteralHeredocTerminator => {
                Class::HereDoc
            }
            Self::ProhibitUnrestrictedNoCritic => Class::Document,
            Self::RequireInitializationForLocalVars => Class::StatementVariable,
            Self::ProhibitVersionStrings => Class::StatementInclude,
            // And `PPI::Token::QuoteLike::Command`: see `elements`.
            Self::ProhibitBacktickOperators => Class::QuoteLikeBacktick,
            Self::ProhibitInteractiveTest
            | Self::ProhibitYadaOperator
            | Self::RequireLocalizedPunctuationVars => Class::Operator,
            Self::ProhibitEvilModules
            | Self::RequireBarewordIncludes
            | Self::ProhibitNoStrict
            | Self::ProhibitConstantPragma
            | Self::ProhibitNoWarnings
            | Self::ProhibitProlongedStrictureOverride => Class::StatementInclude,
            Self::ProhibitMixedBooleanOperators | Self::ProhibitCommaSeparatedStatements => {
                Class::Statement
            }
            // And `PPI::Statement::Include`: see `elements`.
            Self::ProhibitMatchVars => Class::Symbol,
            Self::RequireFilenameMatchesPackage
            | Self::RequireUseStrict
            | Self::ProhibitMultiplePackages
            | Self::RequireEndWithOne
            | Self::RequireUseWarnings
            | Self::RequireExplicitPackage
            | Self::ProhibitAutomaticExportation
            | Self::RequireConsistentNewlines => Class::Document,
            Self::RequireNegativeIndices => Class::StructureSubscript,
            Self::ProhibitLabelsWithSpecialBlockNames => Class::Label,
            Self::ProhibitNestedSubs
            | Self::ProhibitSubroutinePrototypes
            | Self::ProhibitBuiltinHomonyms
            | Self::RequireFinalReturn
            | Self::RequireArgUnpacking => Class::StatementSub,
            Self::ProhibitLeadingZeros => Class::NumberOctal,
            Self::ProhibitConditionalDeclarations
            | Self::ProhibitAugmentedAssignmentInDeclaration => Class::StatementVariable,
            Self::RequireLexicalLoopIterators | Self::ProhibitReadlineInForLoop => {
                Class::StatementCompound
            }
            _ => Class::Word,
        }
    }

    pub const fn explanation(self) -> Explanation {
        match self {
            Self::ProhibitSleepViaSelect => Explanation::Pages(&[168]),
            Self::ProhibitStringyEval => Explanation::Pages(&[161]),
            Self::RequireGlobFunction => Explanation::Pages(&[167]),
            Self::ProhibitOneArgBless => Explanation::Pages(&[365]),
            Self::ProhibitMutatingListFunctions => Explanation::Pages(&[114]),
            Self::ProhibitBarewordDirHandles | Self::ProhibitBarewordFileHandles => {
                Explanation::Pages(&[202, 204])
            }
            Self::ProhibitInteractiveTest => Explanation::Pages(&[218]),
            Self::ProhibitTwoArgOpen => Explanation::Pages(&[207]),
            Self::RequireEncodingWithUtf8Layer => {
                Explanation::Text("Use \":encoding(UTF-8)\" to get strict validation")
            }
            Self::ProhibitEvilModules => Explanation::Text("Find an alternative module"),
            Self::RequireBarewordIncludes => Explanation::Text("Use a bareword instead"),
            Self::RequireFilenameMatchesPackage => {
                Explanation::Text("Correct the filename or package statement")
            }
            Self::ProhibitExplicitReturnUndef => Explanation::Pages(&[199]),
            Self::ProhibitNestedSubs => Explanation::Text(
                "Declaring a named sub inside another named sub does not prevent the inner sub from being global",
            ),
            Self::ProhibitReturnSort => {
                Explanation::Text("Behavior is undefined if called in scalar context")
            }
            Self::ProhibitSubroutinePrototypes => Explanation::Pages(&[194]),
            Self::ProhibitNoStrict | Self::RequireUseStrict => Explanation::Pages(&[429]),
            Self::ProhibitLeadingZeros => Explanation::Pages(&[58]),
            Self::ProhibitConditionalDeclarations => {
                Explanation::Text("Declare variables outside of the condition")
            }
            Self::RequireLexicalLoopIterators => Explanation::Pages(&[108]),
            Self::ProhibitExplicitStdin => Explanation::Pages(&[216, 220, 221]),
            Self::ProhibitMultiplePackages => Explanation::Text("Limit to one per file"),
            Self::ProhibitConstantPragma => Explanation::Pages(&[55]),
            Self::RequireBlockGrep | Self::RequireBlockMap => Explanation::Pages(&[169]),
            Self::ProhibitLabelsWithSpecialBlockNames => Explanation::Text(
                "Use a label that cannot be confused with BEGIN, END, CHECK, INIT, or UNITCHECK blocks.",
            ),
            Self::ProhibitOneArgSelect => Explanation::Pages(&[224]),
            Self::ProhibitYadaOperator => Explanation::Text(
                "The yada operator is a placeholder for code you have not yet written.",
            ),
            Self::ProhibitReadlineInForLoop => Explanation::Pages(&[211]),
            Self::RequireEndWithOne => Explanation::Text("Must end with a recognizable true value"),
            Self::RequireUseWarnings | Self::ProhibitNoWarnings => Explanation::Pages(&[431]),
            Self::RequireExplicitPackage => Explanation::Text("Violates encapsulation"),
            Self::ProhibitUnreachableCode => Explanation::Text("Consider removing it"),
            Self::ProhibitBuiltinHomonyms => Explanation::Pages(&[177]),
            Self::ProhibitIndirectSyntax => Explanation::Pages(&[349]),
            Self::ProhibitProlongedStrictureOverride => Explanation::Pages(&[433]),
            Self::ProhibitAugmentedAssignmentInDeclaration => {
                Explanation::Text("Use simple assignment when initializing variables")
            }
            Self::ProhibitMixedBooleanOperators => Explanation::Pages(&[70]),
            Self::ProhibitMatchVars => Explanation::Pages(&[82]),
            Self::RequireNegativeIndices => Explanation::Pages(&[88]),
            Self::RequireFinalReturn => Explanation::Pages(&[197]),
            Self::RequireBriefOpen => Explanation::Pages(&[209]),
            Self::RequireArgUnpacking => Explanation::Pages(&[178]),
            Self::RequireConsistentNewlines => {
                Explanation::Text("Change your newlines to be the same throughout")
            }
            Self::ProhibitCommaSeparatedStatements => Explanation::Pages(&[68, 71]),
            Self::RequireLocalizedPunctuationVars => Explanation::Pages(&[81, 82]),
            Self::ProhibitAutomaticExportation => {
                Explanation::Text("Use '@EXPORT_OK' or '%EXPORT_TAGS' instead")
            }
            Self::ProhibitImplicitNewlines => Explanation::Pages(&[60, 61]),
            Self::ProhibitFormats => Explanation::Pages(&[449]),
            Self::ProhibitUniversalCan => Explanation::Text("Use eval{$obj->can($pkg)} instead"),
            Self::ProhibitUniversalIsa => Explanation::Text("Use eval{$obj->isa($pkg)} instead"),
            Self::ProhibitVoidGrep | Self::ProhibitVoidMap => {
                Explanation::Text("Use a \"for\" loop instead")
            }
            Self::ProhibitAutoloading => Explanation::Pages(&[393]),
            Self::ProhibitExplicitIsa => Explanation::Pages(&[360]),
            Self::ProtectPrivateVars => Explanation::Text("Use published APIs"),
            Self::RequireQuotedHeredocTerminator => Explanation::Pages(&[64]),
            Self::ProhibitJoinedReadline => Explanation::Pages(&[213]),
            Self::ProhibitUnrestrictedNoCritic => {
                Explanation::Text("Only disable the Policies you really need to disable")
            }
            // The violation carries its own.
            Self::ProhibitSpecialLiteralHeredocTerminator => Explanation::Text(""),
            Self::RequireInitializationForLocalVars => Explanation::Pages(&[78]),
            Self::ProhibitVersionStrings => Explanation::Text("Use a real number instead"),
            Self::RequireCheckedOpen => {
                Explanation::Text("Check the return value of \"open\" for success")
            }
            Self::RequireSimpleSortBlock => Explanation::Pages(&[149]),
            Self::ProhibitBacktickOperators => Explanation::Text("Use IPC::Open3 instead"),
            Self::ProhibitLvalueSubstr | Self::ProhibitShiftRef => Explanation::Pages(&[165]),
            Self::ProhibitExcessMainComplexity
            | Self::ProhibitExcessComplexity
            | Self::ProhibitDeepNests => Explanation::Text("Consider refactoring"),
            Self::ProhibitCascadingIfElse => Explanation::Pages(&[117, 118]),
            Self::ProhibitComplexMappings => Explanation::Pages(&[113]),
            Self::ProhibitHardTabs => Explanation::Pages(&[20]),
            Self::ProhibitReusedNames => Explanation::Text("Invent unique variable names"),
            Self::RequireTestLabels => {
                Explanation::Text("Add a label argument to all Test::More functions")
            }
            Self::ProhibitConditionalUseStatements => {
                Explanation::Text("Use \"require\" to conditionally include a module.")
            }
            Self::ProhibitAmbiguousNames => Explanation::Pages(&[48]),
            Self::ProhibitPackageVars => Explanation::Pages(&[73, 75]),
            Self::ProhibitNegativeExpressionsInUnlessAndUntilConditions => {
                Explanation::Pages(&[99])
            }
            Self::ProhibitManyArgs => Explanation::Pages(&[182]),
            Self::ProhibitMismatchedOperators => {
                Explanation::Text("Numeric/string operators and operands should match")
            }
            Self::ProhibitComplexVersion => Explanation::Text(
                "If the version comes from outside the module, you can get everything from unexpected version changes to denial-of-service attacks.",
            ),
            Self::ProtectPrivateSubs => Explanation::Text("Use published APIs"),
            Self::ProhibitQuotesAsQuotelikeOperatorDelimiters => Explanation::Text(
                "Using quotes as delimiters for quote-like operators obfuscates code",
            ),
            Self::RequireCarping => Explanation::Pages(&[283]),
            Self::RequireCheckingReturnValueOfEval => Explanation::Text(
                "You can't depend upon the value of $@/$EVAL_ERROR to tell whether an eval failed.",
            ),
        }
    }

    /// The policy's own parameters (`supported_parameters`).
    pub const fn parameters(self) -> &'static [&'static str] {
        match self {
            Self::ProhibitStringyEval => &["allow_includes"],
            Self::ProhibitMutatingListFunctions => &["list_funcs", "add_list_funcs"],
            Self::ProhibitEvilModules => &["modules", "modules_file"],
            Self::ProhibitNoStrict
            | Self::ProhibitBuiltinHomonyms
            | Self::RequireLocalizedPunctuationVars => &["allow"],
            Self::ProhibitIndirectSyntax => &["forbid"],
            Self::RequireBriefOpen => &["lines"],
            Self::RequireArgUnpacking => &[
                "short_subroutine_statements",
                "allow_subscripts",
                "allow_delegation_to",
                "allow_closures",
            ],
            Self::RequireFinalReturn => &["terminal_funcs", "terminal_methods"],
            Self::ProhibitCommaSeparatedStatements => {
                &["allow_last_statement_to_be_comma_separated_in_map_and_grep"]
            }
            Self::ProhibitProlongedStrictureOverride => &["statements"],
            Self::ProhibitAugmentedAssignmentInDeclaration => &["allow_our"],
            Self::RequireUseStrict | Self::RequireUseWarnings => &["equivalent_modules"],
            Self::ProhibitNoWarnings => &["allow", "allow_with_category_restriction"],
            Self::RequireExplicitPackage => &["exempt_scripts", "allow_import_of"],
            Self::ProhibitLeadingZeros => &["strict"],
            Self::RequireCheckedOpen => &["autodie_modules"],
            Self::ProhibitBacktickOperators => &["only_in_void_context"],
            Self::ProhibitExcessMainComplexity | Self::ProhibitExcessComplexity => &["max_mccabe"],
            Self::ProhibitCascadingIfElse => &["max_elsif"],
            Self::ProhibitDeepNests => &["max_nests"],
            Self::ProhibitComplexMappings => &["max_statements"],
            Self::ProhibitHardTabs => &["allow_leading_tabs"],
            Self::ProhibitReusedNames => &["allow"],
            Self::RequireTestLabels => &["modules"],
            Self::ProhibitAmbiguousNames => &["forbid"],
            Self::ProhibitPackageVars => &["packages", "add_packages"],
            Self::ProhibitManyArgs => &["max_arguments", "skip_object"],
            Self::ProhibitComplexVersion => &["forbid_use_version"],
            Self::ProtectPrivateSubs => &["private_name_regex", "allow"],
            Self::ProhibitQuotesAsQuotelikeOperatorDelimiters => &[
                "single_quote_allowed_operators",
                "double_quote_allowed_operators",
                "back_quote_allowed_operators",
            ],
            Self::RequireCarping => &[
                "allow_messages_ending_with_newlines",
                "allow_in_main_unless_in_subroutine",
            ],
            _ => &[],
        }
    }

    /// `default_maximum_violations_per_document`.
    pub const fn default_maximum_violations(self) -> Option<usize> {
        match self {
            Self::RequireUseStrict | Self::RequireUseWarnings | Self::RequireExplicitPackage => {
                Some(1)
            }
            _ => None,
        }
    }
}

/// A policy's parameter values.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    pub allow_includes: bool,
    pub list_funcs: HashSet<Vec<u8>>,
    pub evil_modules: HashMap<Vec<u8>, Vec<u8>>,
    pub evil_module_regexes: Vec<(regex::bytes::Regex, Vec<u8>)>,
    pub no_strict_allow: HashSet<Vec<u8>>,
    pub equivalent_modules: HashSet<Vec<u8>>,
    pub leading_zeros_strict: bool,
    pub no_warnings: NoWarnings,
    pub homonyms_allow: HashSet<Vec<u8>>,
    pub punctuation_allow: HashSet<Vec<u8>>,
    pub brief_open_lines: usize,
    pub arg_unpacking: ArgUnpacking,
    pub terminal_funcs: HashSet<Vec<u8>>,
    pub terminal_methods: HashSet<Vec<u8>>,
    pub indirect_forbid: HashSet<Vec<u8>>,
    pub strict_off_statements: usize,
    pub augmented_allow_our: bool,
    pub explicit_package: ExplicitPackage,
    pub autodie_modules: HashSet<Vec<u8>>,
    pub only_in_void_context: bool,
    pub max_mccabe: usize,
    pub max_elsif: usize,
    pub max_nests: usize,
    pub max_statements: usize,
    pub allow_leading_tabs: bool,
    pub reused_allow: HashSet<Vec<u8>>,
    pub test_modules: HashSet<Vec<u8>>,
    pub ambiguous_forbid: HashSet<Vec<u8>>,
    pub packages: HashSet<Vec<u8>>,
    pub many_args: ManyArgs,
    pub forbid_use_version: bool,
    pub private_subs: PrivateSubs,
    pub quote_delimiters: QuoteDelimiters,
    pub carping: Carping,
}

/// `ProtectPrivateSubs`'s parameters: `private_name_regex` in the three
/// patterns the policy builds of it, and `allow`.
#[derive(Clone, Debug, Default)]
pub struct PrivateSubs {
    pub function: Option<regex::bytes::Regex>,
    pub super_call: Option<regex::bytes::Regex>,
    pub method: Option<regex::bytes::Regex>,
    pub allow: HashSet<Vec<u8>>,
}

/// The operators `ProhibitQuotesAsQuotelikeOperatorDelimiters` allows
/// each quote character to delimit.
#[derive(Clone, Debug, Default)]
pub struct QuoteDelimiters {
    pub single: HashSet<Vec<u8>>,
    pub double: HashSet<Vec<u8>>,
    pub back: HashSet<Vec<u8>>,
}

/// `RequireCarping`'s parameters.
#[derive(Clone, Debug, Default)]
pub struct Carping {
    pub allow_messages_ending_with_newlines: bool,
    pub allow_in_main_unless_in_subroutine: bool,
}

/// `ProhibitManyArgs`'s parameters.
#[derive(Clone, Debug, Default)]
pub struct ManyArgs {
    pub max_arguments: usize,
    pub skip_object: bool,
}

/// `RequireArgUnpacking`'s parameters.
#[derive(Clone, Debug, Default)]
pub struct ArgUnpacking {
    pub short_subroutine_statements: usize,
    pub allow_subscripts: bool,
    pub allow_closures: bool,
    pub allow_delegation_to: HashSet<Vec<u8>>,
}

/// `ProhibitNoWarnings`'s parameters.
#[derive(Clone, Debug, Default)]
pub struct NoWarnings {
    pub allow: HashSet<Vec<u8>>,
    pub with_category_restriction: bool,
}

/// `RequireExplicitPackage`'s parameters.
#[derive(Clone, Debug, Default)]
pub struct ExplicitPackage {
    pub exempt_scripts: bool,
    pub allow_import_of: HashSet<Vec<u8>>,
}

/// A violation before it is placed: its description and element.
pub struct Found {
    pub description: Vec<u8>,
    pub element: Id,
    /// Set by the one policy that reports on a token of its own making
    /// instead of an element of the tree.
    pub newline: Option<Newline>,
    /// An explanation of the violation's own, in place of the policy's.
    pub explanation: Option<Vec<u8>>,
}

/// The `PPI::Token::Whitespace` `RequireConsistentNewlines` makes for a
/// newline that differs from the file's first: where it is (the line, and
/// the length of the code before it on that line) and what it holds.
#[derive(Clone, Debug)]
pub struct Newline {
    pub line: usize,
    pub column: usize,
    pub content: Vec<u8>,
}

pub fn found(description: impl Into<Vec<u8>>, element: Id) -> Vec<Found> {
    vec![Found {
        description: description.into(),
        element,
        newline: None,
        explanation: None,
    }]
}

/// `prepare_to_scan_document`.
pub fn prepare_to_scan_document(policy: Policy, critic: &CriticDoc) -> Result<bool, Fatal> {
    match policy {
        Policy::RequireFilenameMatchesPackage | Policy::RequireEndWithOne => Ok(critic.is_module()),
        Policy::RequireLexicalLoopIterators => {
            let version = critic.highest_explicit_perl_version()?;
            Ok(version.is_none_or(|v| v >= Version::decimal(5, 4)))
        }
        Policy::ProhibitLvalueSubstr => severity3::perl_at_least(critic, &Version::decimal(5, 5)),
        Policy::ProhibitShiftRef => {
            severity3::perl_at_least(critic, &Version::dotted(&[5, 8, 8]))
        }
        _ => Ok(true),
    }
}

/// The elements a policy examines, in order.
pub fn elements(policy: Policy, critic: &CriticDoc) -> Vec<Id> {
    match policy.applies_to() {
        Class::Document => vec![DOCUMENT],
        // `applies_to` names two classes: each in turn.
        class if policy == Policy::ProhibitMatchVars => {
            [critic.find(class), critic.find(Class::StatementInclude)].concat()
        }
        class if policy == Policy::ProhibitAmbiguousNames => {
            [critic.find(class), critic.find(Class::StatementVariable)].concat()
        }
        class if policy == Policy::ProhibitPackageVars => [
            critic.find(class),
            critic.find(Class::StatementVariable),
            critic.find(Class::StatementInclude),
        ]
        .concat(),
        class if policy == Policy::ProhibitQuotesAsQuotelikeOperatorDelimiters => [
            critic.find(class),
            critic.find(Class::QuoteLiteral),
            critic.find(Class::QuoteLikeCommand),
            critic.find(Class::QuoteLikeRegexp),
            critic.find(Class::QuoteLikeWords),
            critic.find(Class::RegexpMatch),
            critic.find(Class::RegexpSubstitute),
            critic.find(Class::RegexpTransliterate),
        ]
        .concat(),
        class if policy == Policy::ProhibitBacktickOperators => {
            [critic.find(class), critic.find(Class::QuoteLikeCommand)].concat()
        }
        class => critic.find(class).to_vec(),
    }
}

/// `violates`.
pub fn violates(
    policy: Policy,
    settings: &Settings,
    critic: &CriticDoc,
    elem: Id,
) -> Result<Vec<Found>, Fatal> {
    Ok(match policy {
        Policy::ProhibitSleepViaSelect => prohibit_sleep_via_select(critic, elem)?,
        Policy::ProhibitStringyEval => prohibit_stringy_eval(settings, critic, elem)?,
        Policy::RequireGlobFunction => require_glob_function(critic, elem),
        Policy::ProhibitOneArgBless => prohibit_one_arg_bless(critic, elem),
        Policy::ProhibitMutatingListFunctions => {
            prohibit_mutating_list_functions(settings, critic, elem)?
        }
        Policy::ProhibitBarewordDirHandles => prohibit_bareword_dir_handles(critic, elem)?,
        Policy::ProhibitBarewordFileHandles => prohibit_bareword_file_handles(critic, elem)?,
        Policy::ProhibitInteractiveTest => prohibit_interactive_test(critic, elem),
        Policy::ProhibitTwoArgOpen => prohibit_two_arg_open(critic, elem)?,
        Policy::RequireEncodingWithUtf8Layer => require_encoding_with_utf8_layer(critic, elem),
        Policy::ProhibitEvilModules => prohibit_evil_modules(settings, critic, elem),
        Policy::RequireBarewordIncludes => require_bareword_includes(critic, elem),
        Policy::RequireFilenameMatchesPackage => filename_matches_package(critic),
        Policy::ProhibitExplicitReturnUndef | Policy::ProhibitReturnSort => {
            prohibited_return(policy, critic, elem)
        }
        Policy::ProhibitNestedSubs => prohibit_nested_subs(critic, elem),
        Policy::ProhibitSubroutinePrototypes => prohibit_subroutine_prototypes(critic, elem),
        Policy::ProhibitNoStrict => prohibit_no_strict(settings, critic, elem),
        Policy::RequireUseStrict => require_use_strict(settings, critic),
        Policy::ProhibitLeadingZeros => prohibit_leading_zeros(settings, critic, elem),
        Policy::ProhibitConditionalDeclarations => prohibit_conditional_declarations(critic, elem),
        Policy::RequireLexicalLoopIterators => require_lexical_loop_iterators(critic, elem)?,
        Policy::ProhibitExplicitStdin => prohibit_explicit_stdin(critic, elem),
        Policy::ProhibitMultiplePackages => prohibit_multiple_packages(critic),
        Policy::ProhibitConstantPragma => prohibit_constant_pragma(critic, elem),
        Policy::RequireBlockGrep => require_block_form(critic, elem, b"grep"),
        Policy::RequireBlockMap => require_block_form(critic, elem, b"map"),
        Policy::ProhibitLabelsWithSpecialBlockNames => {
            prohibit_labels_with_special_block_names(critic, elem)
        }
        Policy::ProhibitOneArgSelect => prohibit_one_arg_select(critic, elem),
        Policy::ProhibitYadaOperator => prohibit_yada_operator(critic, elem),
        Policy::ProhibitReadlineInForLoop => prohibit_readline_in_for_loop(critic, elem)?,
        Policy::RequireEndWithOne => require_end_with_one(critic),
        Policy::RequireUseWarnings => require_use_warnings(settings, critic)?,
        Policy::ProhibitNoWarnings => prohibit_no_warnings(settings, critic, elem)?,
        Policy::RequireExplicitPackage => require_explicit_package(settings, critic),
        Policy::ProhibitUnreachableCode => prohibit_unreachable_code(critic, elem)?,
        Policy::ProhibitBuiltinHomonyms => prohibit_builtin_homonyms(settings, critic, elem),
        Policy::ProhibitIndirectSyntax => prohibit_indirect_syntax(settings, critic, elem),
        Policy::ProhibitProlongedStrictureOverride => {
            prohibit_prolonged_stricture_override(settings, critic, elem)
        }
        Policy::ProhibitAugmentedAssignmentInDeclaration => {
            prohibit_augmented_assignment_in_declaration(settings, critic, elem)
        }
        Policy::ProhibitMixedBooleanOperators => prohibit_mixed_boolean_operators(critic, elem),
        Policy::ProhibitMatchVars => prohibit_match_vars(critic, elem),
        Policy::RequireNegativeIndices => require_negative_indices(critic, elem)?,
        Policy::RequireLocalizedPunctuationVars => {
            require_localized_punctuation_vars(settings, critic, elem)
        }
        Policy::ProhibitAutomaticExportation => prohibit_automatic_exportation(critic),
        Policy::RequireFinalReturn => require_final_return(settings, critic, elem)?,
        Policy::ProhibitCommaSeparatedStatements => {
            prohibit_comma_separated_statements(critic, elem)
        }
        Policy::RequireBriefOpen => require_brief_open(settings, critic, elem)?,
        Policy::RequireArgUnpacking => require_arg_unpacking(settings, critic, elem)?,
        Policy::RequireConsistentNewlines => require_consistent_newlines(critic),
        _ => severity3::violates(policy, settings, critic, elem)?,
    })
}

/// `ProhibitSleepViaSelect`.
fn prohibit_sleep_via_select(critic: &CriticDoc, elem: Id) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    let text = || doc.content(elem);
    if text() != b"select" || !is_function_call(doc, elem) {
        return Ok(Vec::new());
    }
    let arguments = parse_arg_list(doc, elem);
    if arguments.len() != 4 {
        return Ok(Vec::new());
    }
    for argument in &arguments[..3] {
        if !first_is(doc, argument, b"undef")? {
            return Ok(Vec::new());
        }
    }
    if first_is(doc, &arguments[3], b"undef")? {
        return Ok(Vec::new());
    }
    Ok(found("\"select\" used to emulate \"sleep\"", elem))
}

/// `ProhibitStringyEval`.
fn prohibit_stringy_eval(
    settings: &Settings,
    critic: &CriticDoc,
    elem: Id,
) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    let text = || doc.content(elem);
    if text() != b"eval" || !is_function_call(doc, elem) {
        return Ok(Vec::new());
    }
    let Some(argument) = first_arg(doc, elem) else {
        return Ok(Vec::new());
    };
    if doc.isa(argument, Class::StructureBlock) {
        return Ok(Vec::new());
    }
    if settings.allow_includes && string_eval_is_an_include(doc, argument)? {
        return Ok(Vec::new());
    }
    Ok(found("Expression form of \"eval\"", elem))
}

/// `RequireGlobFunction`.
fn require_glob_function(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let text = || doc.content(elem);
    if text().iter().any(|&c| c == b'*' || c == b'?') {
        found("Glob written as <...>", elem)
    } else {
        Vec::new()
    }
}

/// `ProhibitOneArgBless`.
fn prohibit_one_arg_bless(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let text = || doc.content(elem);
    if text() != b"bless" || !is_function_call(doc, elem) {
        return Vec::new();
    }
    if parse_arg_list(doc, elem).len() == 1 {
        found("One-argument \"bless\" used", elem)
    } else {
        Vec::new()
    }
}

/// `ProhibitMutatingListFunctions`.
fn prohibit_mutating_list_functions(
    settings: &Settings,
    critic: &CriticDoc,
    elem: Id,
) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    let text = || doc.content(elem);
    if !settings.list_funcs.contains(&text()) || !is_function_call(doc, elem) {
        return Ok(Vec::new());
    }
    let Some(first) = first_arg(doc, elem) else {
        return Ok(Vec::new());
    };
    if !doc.isa(first, Class::StructureBlock) || !has_topic_side_effect(doc, first)? {
        return Ok(Vec::new());
    }
    Ok(found("Don't modify $_ in list functions", elem))
}

/// `ProhibitBarewordDirHandles`.
fn prohibit_bareword_dir_handles(critic: &CriticDoc, elem: Id) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    let text = || doc.content(elem);
    if text() != b"opendir" || !is_function_call(doc, elem) {
        return Ok(Vec::new());
    }
    let args = parse_arg_list(doc, elem);
    let Some(first) = args.first().filter(|a| a.defined()) else {
        return Ok(Vec::new());
    };
    let Some(mut token) = first.first()?.cloned() else {
        return Ok(Vec::new());
    };
    if token.isa(doc, Class::Word) && token.content(doc) == b"local" {
        let Some(next) = first.second()?.cloned() else {
            return Ok(Vec::new());
        };
        token = next;
    }
    if token.isa(doc, Class::Cast) && token.content(doc) == b"\\" {
        let Some(next) = first.second()?.cloned() else {
            return Ok(Vec::new());
        };
        token = next;
    }
    let content = token.content(doc);
    if token.isa(doc, Class::Symbol) {
        if content.first() == Some(&b'*') {
            return Ok(found("Bareword dir handle opened", elem));
        }
    } else if token.isa(doc, Class::Word) && content != b"my" && content != b"our" {
        return Ok(found("Bareword dir handle opened", elem));
    }
    Ok(Vec::new())
}

/// `ProhibitBarewordFileHandles`.
fn prohibit_bareword_file_handles(critic: &CriticDoc, elem: Id) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    let text = || doc.content(elem);
    if !matches!(text().as_slice(), b"open" | b"sysopen") || !is_function_call(doc, elem) {
        return Ok(Vec::new());
    }
    let args = parse_arg_list(doc, elem);
    let first_token = match args.first() {
        None | Some(Arg::Nodes(None)) => return Ok(Vec::new()),
        Some(Arg::Elem(e)) => {
            if doc.class(*e) != Class::StatementScheduled {
                return Ok(Vec::new());
            }
            doc.schild(*e, 0).map(super::utils::Node::Elem)
        }
        Some(arg @ Arg::Nodes(Some(_))) => arg.first()?.cloned(),
    };
    let Some(first_token) = first_token else {
        return Ok(Vec::new());
    };
    if first_token.isa(doc, Class::Word) {
        let content = first_token.content(doc);
        if content != b"my" && !matches!(content.as_slice(), b"STDIN" | b"STDOUT" | b"STDERR") {
            return Ok(found("Bareword file handle opened", elem));
        }
    }
    Ok(Vec::new())
}

/// `ProhibitInteractiveTest`.
fn prohibit_interactive_test(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let text = || doc.content(elem);
    if text() == b"-t" {
        found("Use IO::Interactive::is_interactive() instead of -t", elem)
    } else {
        Vec::new()
    }
}

/// `ProhibitTwoArgOpen`.
fn prohibit_two_arg_open(critic: &CriticDoc, elem: Id) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    let text = || doc.content(elem);
    if text() != b"open" || !is_function_call(doc, elem) {
        return Ok(Vec::new());
    }
    let version = critic.highest_explicit_perl_version()?;
    if version.is_some_and(|v| v < Version::decimal(5, 6)) {
        return Ok(Vec::new());
    }
    let args = parse_arg_list(doc, elem);
    if args.len() > 2 {
        return Ok(Vec::new());
    }
    if args.len() == 2 {
        let Some(second) = args[1].first()? else {
            return Err("Can't call method \"isa\" on an undefined value".to_string());
        };
        if second.isa(doc, Class::Quote) && matches!(second.string(doc).as_slice(), b"-|" | b"|-") {
            return Ok(Vec::new());
        }
    }
    Ok(found("Two-argument \"open\" used", elem))
}

/// `RequireEncodingWithUtf8Layer`.
fn require_encoding_with_utf8_layer(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let text = || doc.content(elem);
    let args = match text().as_slice() {
        b"binmode" | b"open" => parse_arg_list(doc, elem),
        _ => return Vec::new(),
    };
    let encoding = if text() == b"binmode" {
        args.get(1).and_then(|a| argument_string(doc, a))
    } else {
        if args.len() < 3 {
            return Vec::new();
        }
        argument_string(doc, &args[1]).map(|s| strip_open_mode(&s))
    };
    let Some(encoding) = encoding.filter(|e| !e.is_empty() && e != b"0") else {
        return Vec::new();
    };
    if mentions_utf8_layer(&encoding) {
        found("I/O layer \":utf8\" used", elem)
    } else {
        Vec::new()
    }
}

/// `ProhibitEvilModules`.
fn prohibit_evil_modules(settings: &Settings, critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let module = doc.include_module(elem);
    if module.is_empty() || module == b"0" {
        return Vec::new();
    }
    let description = settings.evil_modules.get(&module).map_or_else(
        || {
            settings
                .evil_module_regexes
                .iter()
                .find(|(re, _)| re.is_match(&module))
                .map(|(_, d)| d.clone())
        },
        |d| Some(d.clone()),
    );
    description.map_or_else(Vec::new, |d| {
        let d = if d.is_empty() || d == b"0" {
            let mut s = b"Prohibited module \"".to_vec();
            s.extend(&module);
            s.extend(b"\" used");
            s
        } else {
            d
        };
        found(d, elem)
    })
}

/// `RequireBarewordIncludes`.
fn require_bareword_includes(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let Some(child) = doc.schild(elem, 1) else {
        return Vec::new();
    };
    if !doc.isa(child, Class::Quote) {
        return Vec::new();
    }
    let mut description = b"\"".to_vec();
    description.extend(doc.include_type(elem).unwrap_or_default());
    description.extend(b"\" statement with library name as string");
    found(description, elem)
}

/// `ProhibitExplicitReturnUndef and ProhibitReturnSort`.
fn prohibited_return(policy: Policy, critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let text = || doc.content(elem);
    if text() != b"return" || is_hash_key(doc, elem) {
        return Vec::new();
    }
    let Some(sib) = doc.snext_sibling(elem) else {
        return Vec::new();
    };
    let (word, description): (&[u8], &str) = if policy == Policy::ProhibitReturnSort {
        (b"sort", "\"return\" statement followed by \"sort\"")
    } else {
        (b"undef", "\"return\" statement with explicit \"undef\"")
    };
    if doc.isa(sib, Class::Word) && doc.text(sib) == word {
        found(description, elem)
    } else {
        Vec::new()
    }
}

/// `ProhibitNestedSubs`.
fn prohibit_nested_subs(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    if doc.isa(elem, Class::StatementScheduled) || doc.declaration_type(elem, false).is_some() {
        return Vec::new();
    }
    let mut outer = doc.parent(elem);
    while let Some(o) = outer {
        if doc.isa(o, Class::StatementSub) && !doc.isa(o, Class::StatementScheduled) {
            return found("Nested named subroutine", elem);
        }
        outer = doc.parent(o);
    }
    Vec::new()
}

/// `ProhibitSubroutinePrototypes`.
/// `PPI::Statement::Sub::prototype`: the prototype's content without
/// its parentheses and whitespace.
pub fn sub_prototype(doc: &Doc, elem: Id) -> Option<Vec<u8>> {
    doc.children(elem)
        .iter()
        .copied()
        .find(|&c| doc.isa(c, Class::Prototype))
        .map(|p| {
            let content = doc.text(p);
            let content = content.strip_prefix(b"(").unwrap_or(content);
            let content = content.strip_suffix(b")").unwrap_or(content);
            content
                .iter()
                .copied()
                .filter(|&c| !super::ppi::is_space(c))
                .collect::<Vec<u8>>()
        })
}

fn prohibit_subroutine_prototypes(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let prototype = sub_prototype(doc, elem);
    match prototype {
        Some(p) if !p.is_empty() && p != b"0" => found("Subroutine prototypes used", elem),
        _ => Vec::new(),
    }
}

/// `ProhibitNoStrict`.
fn prohibit_no_strict(settings: &Settings, critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    if doc.include_type(elem).as_deref() != Some(b"no") || doc.include_pragma(elem) != b"strict" {
        return Vec::new();
    }
    let Some(statement) = doc.statement(elem) else {
        return Vec::new();
    };
    let content = doc.content(statement);
    let words: Vec<Vec<u8>> = content
        .split(|c| !c.is_ascii_lowercase())
        .filter(|w| !w.is_empty() && !matches!(*w, b"qw" | b"no" | b"strict"))
        .map(<[u8]>::to_vec)
        .collect();
    if !words.is_empty() && words.iter().all(|w| settings.no_strict_allow.contains(w)) {
        return Vec::new();
    }
    found("Stricture disabled", elem)
}

/// `ProhibitLeadingZeros`.
fn prohibit_leading_zeros(settings: &Settings, critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let text = || doc.content(elem);
    let content = text();
    if !has_leading_zero(&content) {
        return Vec::new();
    }
    let mut description = b"Integer with leading zeros: \"".to_vec();
    description.extend(&content);
    description.push(b'"');
    if settings.leading_zeros_strict {
        return found(description, elem);
    }
    if is_permission_argument(doc, elem) {
        return Vec::new();
    }
    found(description, elem)
}

/// `ProhibitConditionalDeclarations`.
fn prohibit_conditional_declarations(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    if doc.declaration_type(elem, true).as_deref() == Some(b"local") {
        return Vec::new();
    }
    let conditional = doc.find_first(elem, |d, e| {
        if !matches!(
            d.content(e).as_slice(),
            b"if" | b"while" | b"foreach" | b"for" | b"until" | b"unless"
        ) {
            return None;
        }
        if !d.isa(e, Class::Word) || is_hash_key(d, e) || is_method_call(d, e) {
            return None;
        }
        Some(true)
    });
    if conditional.is_some() {
        found("Variable declared in conditional statement", elem)
    } else {
        Vec::new()
    }
}

/// `RequireLexicalLoopIterators`.
fn require_lexical_loop_iterators(critic: &CriticDoc, elem: Id) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    if doc.compound_type(elem)? != Some("foreach") {
        return Ok(Vec::new());
    }
    let Some(first) = doc.schild(elem, 0) else {
        return Ok(Vec::new());
    };
    let start = isize::from(doc.class(first) == Class::Label);
    let Some(scope) = doc.schild(elem, start + 1) else {
        return Ok(Vec::new());
    };
    if doc.isa(scope, Class::StructureList) || doc.is(scope, "my") {
        return Ok(Vec::new());
    }
    Ok(found("Loop iterator is not lexical", elem))
}

/// `ProhibitExplicitStdin`.
fn prohibit_explicit_stdin(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    if critic.doc.content(elem) != b"<STDIN>" {
        return Vec::new();
    }
    found(
        "Use \"<>\" or \"<ARGV>\" or a prompting module instead of \"<STDIN>\"",
        elem,
    )
}

/// `ProhibitMultiplePackages`: every `package` statement after the first.
fn prohibit_multiple_packages(critic: &CriticDoc) -> Vec<Found> {
    critic
        .find(Class::StatementPackage)
        .iter()
        .skip(1)
        .flat_map(|&package| found("Multiple \"package\" declarations", package))
        .collect()
}

/// `ProhibitConstantPragma`.
fn prohibit_constant_pragma(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    if doc.include_type(elem).as_deref() == Some(b"use") && doc.include_pragma(elem) == b"constant"
    {
        found("Pragma \"constant\" used", elem)
    } else {
        Vec::new()
    }
}

/// `RequireBlockGrep` and `RequireBlockMap`: the function's first argument
/// is a block.
fn require_block_form(critic: &CriticDoc, elem: Id, function: &[u8]) -> Vec<Found> {
    let doc = &critic.doc;
    if doc.content(elem) != function || !is_function_call(doc, elem) {
        return Vec::new();
    }
    let Some(arg) = first_arg(doc, elem) else {
        return Vec::new();
    };
    if doc.isa(arg, Class::StructureBlock) {
        return Vec::new();
    }
    let mut description = b"Expression form of \"".to_vec();
    description.extend(function);
    description.push(b'"');
    found(description, elem)
}

/// `ProhibitLabelsWithSpecialBlockNames`.
fn prohibit_labels_with_special_block_names(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let content = critic.doc.content(elem);
    // `s/ \s* : \z //xms`
    let label = content
        .strip_suffix(b":")
        .map_or(content.as_slice(), |rest| {
            let end = rest
                .iter()
                .rposition(|&c| !is_space(c))
                .map_or(0, |i| i + 1);
            &rest[..end]
        });
    if matches!(label, b"BEGIN" | b"END" | b"INIT" | b"CHECK" | b"UNITCHECK") {
        found("Special block name used as label.", elem)
    } else {
        Vec::new()
    }
}

/// `ProhibitOneArgSelect`.
fn prohibit_one_arg_select(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    if doc.content(elem) != b"select" || !is_function_call(doc, elem) {
        return Vec::new();
    }
    if parse_arg_list(doc, elem).len() == 1 {
        found("One-argument \"select\" used", elem)
    } else {
        Vec::new()
    }
}

/// `ProhibitYadaOperator`: `...` with something significant on both sides
/// is taken for the range operator.
fn prohibit_yada_operator(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    if doc.content(elem) != b"..." {
        return Vec::new();
    }
    if doc.snext_sibling(elem).is_some() && doc.sprevious_sibling(elem).is_some() {
        return Vec::new();
    }
    found("yada operator (...) used", elem)
}

/// `ProhibitReadlineInForLoop`.
fn prohibit_readline_in_for_loop(critic: &CriticDoc, elem: Id) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    if doc.compound_type(elem)? != Some("foreach") {
        return Ok(Vec::new());
    }
    let Some(list) = doc
        .schildren(elem)
        .into_iter()
        .find(|&child| doc.isa(child, Class::StructureList))
    else {
        return Ok(Vec::new());
    };
    let readline = doc.find_first(list, |d, e| Some(d.isa(e, Class::QuoteLikeReadline)));
    Ok(readline.map_or_else(Vec::new, |readline| {
        found("Readline inside \"for\" loop", readline)
    }))
}

/// `RequireEndWithOne`: the last statement before `__END__` or `__DATA__`
/// is `1;`.
fn require_end_with_one(critic: &CriticDoc) -> Vec<Found> {
    let doc = &critic.doc;
    let last = doc.schildren(DOCUMENT).into_iter().rfind(|&child| {
        !doc.isa(child, Class::StatementEnd) && !doc.isa(child, Class::StatementData)
    });
    let Some(last) = last else {
        return Vec::new();
    };
    if doc.class(last) == Class::Statement && is_one_statement(&doc.content(last)) {
        return Vec::new();
    }
    found("Module does not end with \"1;\"", last)
}

/// `m{\A 1 \s* ; \z}xms`.
fn is_one_statement(content: &[u8]) -> bool {
    content
        .strip_prefix(b"1")
        .and_then(|rest| rest.strip_suffix(b";"))
        .is_some_and(|middle| middle.iter().all(|&c| is_space(c)))
}

/// `ProhibitBuiltinHomonyms`.
fn prohibit_builtin_homonyms(settings: &Settings, critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    if doc.isa(elem, Class::StatementScheduled) {
        return Vec::new();
    }
    let name = doc.sub_name(elem);
    if matches!(
        name.as_slice(),
        b"import" | b"unimport" | b"AUTOLOAD" | b"DESTROY"
    ) && doc.declaration_type(elem, false).is_none()
    {
        return Vec::new();
    }
    if settings.homonyms_allow.contains(&name) {
        return Vec::new();
    }
    let kind: &[u8] = if is_perl_builtin(&name) {
        b"function"
    } else if is_perl_bareword(&name) {
        b"keyword"
    } else {
        return Vec::new();
    };
    let mut description = b"Subroutine name is a homonym for builtin ".to_vec();
    description.extend(kind);
    description.push(b' ');
    description.extend(&name);
    found(description, elem)
}

/// `ProhibitIndirectSyntax`.
fn prohibit_indirect_syntax(settings: &Settings, critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let content = doc.content(elem);
    if !settings.indirect_forbid.contains(&content) || !is_function_call(doc, elem) {
        return Vec::new();
    }
    let Some(object) = doc.snext_sibling(elem) else {
        return Vec::new();
    };
    let indirect = doc.isa(object, Class::Word)
        || doc.isa(object, Class::Symbol) && doc.text(object).first() == Some(&b'$')
        || doc.isa(object, Class::StructureBlock);
    if !indirect {
        return Vec::new();
    }
    if doc.snext_sibling(object).is_some_and(|operator| {
        doc.isa(operator, Class::Operator)
            && matches!(doc.content(operator).as_slice(), b"," | b"=>")
    }) {
        return Vec::new();
    }
    let mut description = b"Subroutine \"".to_vec();
    description.extend(&content);
    description.extend(b"\" called using indirect syntax");
    found(description, elem)
}

/// `ProhibitProlongedStrictureOverride`: `no strict` in force for more
/// than `statements` statements.
fn prohibit_prolonged_stricture_override(
    settings: &Settings,
    critic: &CriticDoc,
    elem: Id,
) -> Vec<Found> {
    let doc = &critic.doc;
    if doc.include_type(elem).as_deref() != Some(b"no") || doc.include_module(elem) != b"strict" {
        return Vec::new();
    }
    let mut sibling = doc.snext_sibling(elem);
    for _ in 0..=settings.strict_off_statements {
        let Some(sib) = sibling else {
            return Vec::new();
        };
        if doc.isa(sib, Class::StatementInclude)
            && doc.include_type(sib).as_deref() == Some(b"use")
            && doc.include_module(sib) == b"strict"
        {
            return Vec::new();
        }
        sibling = doc.snext_sibling(sib);
    }
    found("Don't turn off strict for large blocks of code", elem)
}

/// `ProhibitAugmentedAssignmentInDeclaration`.
fn prohibit_augmented_assignment_in_declaration(
    settings: &Settings,
    critic: &CriticDoc,
    elem: Id,
) -> Vec<Found> {
    let doc = &critic.doc;
    if settings.augmented_allow_our && doc.declaration_type(elem, true).as_deref() == Some(b"our") {
        return Vec::new();
    }
    let Some(&operator) = doc
        .children(elem)
        .iter()
        .find(|&&child| doc.isa(child, Class::Operator))
    else {
        return Vec::new();
    };
    let op = doc.content(operator);
    if !matches!(
        op.as_slice(),
        b"**="
            | b"+="
            | b"-="
            | b".="
            | b"*="
            | b"/="
            | b"%="
            | b"x="
            | b"&="
            | b"|="
            | b"^="
            | b"<<="
            | b">>="
            | b"&&="
            | b"||="
            | b"//="
    ) {
        return Vec::new();
    }
    let mut description = b"Augmented assignment operator '".to_vec();
    description.extend(&op);
    description.extend(b"' used in declaration");
    found(description, operator)
}

/// `ProhibitMixedBooleanOperators`.
fn prohibit_mixed_boolean_operators(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    // `ref $elem`: the class itself, not what it inherits from.
    if matches!(
        doc.class(elem),
        Class::StatementScheduled
            | Class::StatementPackage
            | Class::StatementInclude
            | Class::StatementSub
            | Class::StatementVariable
            | Class::StatementCompound
            | Class::StatementData
            | Class::StatementEnd
    ) {
        return Vec::new();
    }
    // Nested statements are judged on their own.
    let has = |low: bool| {
        doc.find_first(elem, |d, e| {
            if d.isa(e, Class::Statement) {
                return None;
            }
            let content = d.content(e);
            let wanted = if low {
                matches!(content.as_slice(), b"not" | b"or" | b"and")
            } else {
                matches!(
                    content.as_slice(),
                    b"!" | b"||" | b"&&" | b"||=" | b"&&=" | b"//="
                )
            };
            Some(d.isa(e, Class::Operator) && wanted)
        })
        .is_some()
    };
    if has(true) && has(false) {
        found("Mixed high and low-precedence booleans", elem)
    } else {
        Vec::new()
    }
}

/// `ProhibitMatchVars`: the match variables, and `use English` importing
/// them.
fn prohibit_match_vars(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let violation = if doc.isa(elem, Class::StatementInclude) {
        doc.include_type(elem).as_deref() == Some(b"use")
            && doc.include_module(elem) == b"English"
            && use_english_imports_match_vars(&doc.content(elem))
    } else {
        doc.isa(elem, Class::Symbol)
            && matches!(
                doc.content(elem).as_slice(),
                b"$`" | b"$&" | b"$'" | b"$MATCH" | b"$PREMATCH" | b"$POSTMATCH"
            )
    };
    if violation {
        found("Match variable used", elem)
    } else {
        Vec::new()
    }
}

/// `_is_use_english`'s two patterns: a bare `use English;` is another
/// policy's, an import list naming a match variable is this one's.
fn use_english_imports_match_vars(content: &[u8]) -> bool {
    static BARE: std::sync::LazyLock<regex::bytes::Regex> = std::sync::LazyLock::new(|| {
        regex::bytes::Regex::new(r"(?s-u)\Ause\s+English\s*;\z").expect("a valid pattern")
    });
    static MATCH: std::sync::LazyLock<regex::bytes::Regex> = std::sync::LazyLock::new(|| {
        regex::bytes::Regex::new(r"(?s-u)\$(?:PRE|POST|)MATCH").expect("a valid pattern")
    });
    !BARE.is_match(content) && MATCH.is_match(content)
}

/// A variable's name after its `$` (`m/\A \$ (.*) \z/xms`).
fn after_sigil(content: &[u8], sigil: &[u8]) -> Option<Vec<u8>> {
    content.strip_prefix(sigil).map(<[u8]>::to_vec)
}

/// `_is_bad_var_in_index`: the array an index expression counts from
/// (`$#arr`, `$#{$arr}`, `$#$arr`, `@arr`, `@{$arr}`, `@$arr`), whether it
/// is a reference and whether it is a last index. Takes what it reads off
/// the front of `expr`.
fn bad_var_in_index(doc: &Doc, expr: &mut Vec<Id>) -> Result<Option<(Vec<u8>, bool, bool)>, Fatal> {
    let first = expr.remove(0);
    if doc.isa(first, Class::ArrayIndex) {
        return Ok(after_sigil(&doc.content(first), b"$#").map(|name| (name, false, true)));
    }
    if doc.isa(first, Class::Cast) {
        let cast = doc.content(first);
        if cast != b"$#" && cast != b"@" {
            return Ok(None);
        }
        let is_index = cast == b"$#";
        if expr.is_empty() {
            return Err("Can't call method \"isa\" on an undefined value".to_string());
        }
        let variable = expr.remove(0);
        let symbol = if doc.isa(variable, Class::StructureBlock) {
            let [statement] = doc.schildren(variable)[..] else {
                return Ok(None);
            };
            if !doc.isa(statement, Class::Statement) {
                return Ok(None);
            }
            let [symbol] = doc.schildren(statement)[..] else {
                return Ok(None);
            };
            if !doc.isa(symbol, Class::Symbol) {
                return Ok(None);
            }
            symbol
        } else if doc.isa(variable, Class::Symbol) {
            variable
        } else {
            return Ok(None);
        };
        return Ok(after_sigil(&doc.content(symbol), b"$").map(|name| (name, true, is_index)));
    }
    if doc.isa(first, Class::Symbol) {
        return Ok(after_sigil(&doc.content(first), b"@").map(|name| (name, false, false)));
    }
    Ok(None)
}

/// `_is_dereferencer`.
fn is_dereferencer(doc: &Doc, elem: Option<Id>) -> bool {
    elem.is_some_and(|e| {
        doc.isa(e, Class::Operator) && doc.content(e) == b"->" || doc.isa(e, Class::Cast)
    })
}

/// `RequireNegativeIndices`: `$arr[$#arr]` and `$arr[@arr - 1]` for
/// `$arr[-1]`.
fn require_negative_indices(critic: &CriticDoc, elem: Id) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    if doc.braces(elem) != Some("[]") {
        return Ok(Vec::new());
    }
    // `_is_bad_index`.
    let [expression] = doc.schildren(elem)[..] else {
        return Ok(Vec::new());
    };
    if !doc.isa(expression, Class::StatementExpression) {
        return Ok(Vec::new());
    }
    let mut expr = doc.schildren(expression);
    if expr.is_empty() || expr.len() > 4 {
        return Ok(Vec::new());
    }
    let Some((name, is_ref, is_index)) = bad_var_in_index(doc, &mut expr)? else {
        return Ok(Vec::new());
    };
    if !is_true(&name) {
        return Ok(Vec::new());
    }
    if !(expr.is_empty() && is_index) {
        // `_is_minus_number`.
        let [op, number] = expr[..] else {
            return Ok(Vec::new());
        };
        if !doc.isa(op, Class::Operator)
            || doc.content(op) != b"-"
            || !doc.isa(number, Class::Number)
        {
            return Ok(Vec::new());
        }
    }
    // `_is_array_name`.
    let mut is_ref = is_ref;
    let Some(mut sib) = doc.sprevious_sibling(elem) else {
        return Ok(Vec::new());
    };
    if doc.isa(sib, Class::Operator) && doc.content(sib) == b"->" {
        if !is_ref {
            return Ok(Vec::new());
        }
        is_ref = false;
        let Some(previous) = doc.sprevious_sibling(sib) else {
            return Ok(Vec::new());
        };
        sib = previous;
    }
    if !doc.isa(sib, Class::Symbol) || after_sigil(&doc.content(sib), b"$").as_ref() != Some(&name)
    {
        return Ok(Vec::new());
    }
    let cousin = doc.sprevious_sibling(sib);
    if is_ref != is_dereferencer(doc, cousin) {
        return Ok(Vec::new());
    }
    if is_ref && is_dereferencer(doc, cousin.and_then(|c| doc.sprevious_sibling(c))) {
        return Ok(Vec::new());
    }
    Ok(found("Negative array index should be used", elem))
}

/// `PPI::Token::Symbol::canonical`: without its first run of whitespace,
/// `'` as `::`, and `main` put before a leading `::`.
pub fn canonical_symbol(content: &[u8]) -> Vec<u8> {
    let mut symbol = Vec::with_capacity(content.len());
    let space = content.iter().position(|&c| is_space(c));
    let space_end = space.map_or(0, |start| {
        start
            + content[start..]
                .iter()
                .take_while(|&&c| is_space(c))
                .count()
    });
    for (i, &c) in content.iter().enumerate() {
        if space.is_some_and(|start| i >= start && i < space_end) {
            continue;
        }
        if c == b'\'' {
            symbol.extend(b"::");
        } else {
            symbol.push(c);
        }
    }
    if let Some(at) = (1..symbol.len()).find(|&i| {
        symbol[i..].starts_with(b"::") && matches!(symbol[i - 1], b'$' | b'@' | b'%' | b'&' | b'*')
    }) {
        symbol.splice(at..at, *b"main");
    }
    symbol
}

/// `PPI::Token::Symbol::symbol`: the variable a symbol token refers to
/// (`$foo[0]` is `@foo`).
fn symbol_name(doc: &Doc, elem: Id) -> Vec<u8> {
    let mut symbol = canonical_symbol(&doc.content(elem));
    let Some(&sigil) = symbol.first() else {
        return symbol;
    };
    if sigil == b'&' {
        return symbol;
    }
    let Some(braces) = doc
        .snext_sibling(elem)
        .filter(|&after| doc.class(after).is_structure())
        .and_then(|after| doc.braces(after))
    else {
        return symbol;
    };
    match sigil {
        b'$' => {
            let cast = doc.sprevious_sibling(elem).is_some_and(|before| {
                doc.isa(before, Class::Cast)
                    && matches!(doc.content(before).as_slice(), b"$" | b"@" | b"%")
            });
            if !cast {
                match braces {
                    "[]" => symbol[0] = b'@',
                    "{}" => symbol[0] = b'%',
                    _ => {}
                }
            }
        }
        b'@' if braces == "{}" => symbol[0] = b'%',
        b'%' if braces == "[]" => symbol[0] = b'@',
        _ => {}
    }
    symbol
}

/// `_is_non_local_magic_dest`: the magic variable an assignment's
/// destination names without `local` or `my`.
fn non_local_magic_dest(settings: &Settings, doc: &Doc, elem: Id) -> Option<Id> {
    if doc.sprevious_sibling(elem).is_some_and(|modifier| {
        doc.isa(modifier, Class::Word)
            && matches!(doc.content(modifier).as_slice(), b"local" | b"my")
    }) {
        return None;
    }
    if doc.isa(elem, Class::Symbol) {
        // `_is_magic_var`.
        if settings.punctuation_allow.contains(&symbol_name(doc, elem)) {
            return None;
        }
        return (doc.isa(elem, Class::Magic) || is_perl_global(&doc.content(elem))).then_some(elem);
    }
    if doc.isa(elem, Class::StructureList) || doc.isa(elem, Class::StatementExpression) {
        return doc
            .schildren(elem)
            .into_iter()
            .find_map(|child| non_local_magic_dest(settings, doc, child));
    }
    None
}

/// `RequireLocalizedPunctuationVars`.
fn require_localized_punctuation_vars(
    settings: &Settings,
    critic: &CriticDoc,
    elem: Id,
) -> Vec<Found> {
    let doc = &critic.doc;
    if doc.content(elem) != b"=" {
        return Vec::new();
    }
    let Some(mut destination) = doc.sprevious_sibling(elem) else {
        return Vec::new();
    };
    while doc.isa(destination, Class::StructureSubscript) {
        let Some(previous) = doc.sprevious_sibling(destination) else {
            return Vec::new();
        };
        destination = previous;
    }
    let Some(variable) = non_local_magic_dest(settings, doc, destination) else {
        return Vec::new();
    };
    let mut description = b"Magic variable \"".to_vec();
    description.extend(doc.content(variable));
    description.extend(b"\" should be assigned as \"local\"");
    found(description, elem)
}

/// `PPI::Statement::Variable::variables` for an `our` declaration: the
/// canonical names it declares.
pub fn our_variables(doc: &Doc, elem: Id) -> Vec<Vec<u8>> {
    let mut schildren = doc.schildren(elem);
    if schildren.first().is_some_and(|&f| doc.isa(f, Class::Label)) {
        schildren.remove(0);
    }
    let Some(&second) = schildren.get(1) else {
        return Vec::new();
    };
    let symbols = if doc.isa(second, Class::Symbol) {
        vec![second]
    } else if doc.isa(second, Class::StructureList) {
        match doc.schild(second, 0) {
            Some(expression) if doc.isa(expression, Class::StatementExpression) => doc
                .schildren(expression)
                .into_iter()
                .filter(|&child| doc.isa(child, Class::Symbol))
                .collect(),
            _ => Vec::new(),
        }
    } else {
        Vec::new()
    };
    symbols
        .into_iter()
        .map(|symbol| canonical_symbol(&doc.content(symbol)))
        .collect()
}

/// `ProhibitAutomaticExportation`: a module that uses Exporter and fills
/// `@EXPORT`.
fn prohibit_automatic_exportation(critic: &CriticDoc) -> Vec<Found> {
    static EXPORTER: std::sync::LazyLock<regex::bytes::Regex> = std::sync::LazyLock::new(|| {
        regex::bytes::Regex::new(r"(?s-u)\bExporter\b").expect("a valid pattern")
    });
    static VARS: std::sync::LazyLock<regex::bytes::Regex> = std::sync::LazyLock::new(|| {
        regex::bytes::Regex::new(r"(?s-u)@EXPORT\b").expect("a valid pattern")
    });
    static PACKAGE: std::sync::LazyLock<regex::bytes::Regex> = std::sync::LazyLock::new(|| {
        regex::bytes::Regex::new(r"(?s-u)\A@\S+::EXPORT\z").expect("a valid pattern")
    });
    let doc = &critic.doc;
    if !critic
        .find(Class::StatementInclude)
        .iter()
        .any(|&include| EXPORTER.is_match(&doc.content(include)))
    {
        return Vec::new();
    }
    let export = doc.find_first(DOCUMENT, |d, e| {
        let our = d.isa(e, Class::StatementVariable)
            && d.declaration_type(e, true).as_deref() == Some(b"our")
            && our_variables(d, e).iter().any(|v| v == b"@EXPORT");
        let vars = d.isa(e, Class::StatementInclude)
            && d.include_pragma(e) == b"vars"
            && VARS.is_match(&d.content(e));
        let package = d.isa(e, Class::Symbol) && PACKAGE.is_match(&d.content(e));
        Some(our || vars || package)
    });
    export.map_or_else(Vec::new, |export| {
        found("Symbols are exported by default", export)
    })
}

/// `_is_return_or_goto_stmnt`.
fn is_return_or_goto(doc: &Doc, statement: Id) -> bool {
    doc.isa(statement, Class::StatementBreak)
        && doc
            .schild(statement, 0)
            .is_some_and(|first| matches!(doc.content(first).as_slice(), b"return" | b"goto"))
}

/// `_is_terminal_stmnt`: a call of a function or a method that does not
/// return.
fn is_terminal_statement(settings: &Settings, doc: &Doc, statement: Id) -> bool {
    if !doc.isa(statement, Class::Statement) {
        return false;
    }
    let Some(first) = doc.schild(statement, 0) else {
        return false;
    };
    if settings.terminal_funcs.contains(&doc.content(first)) {
        return true;
    }
    let Some(second) = doc.schild(statement, 1) else {
        return false;
    };
    if !doc.isa(second, Class::Operator) || doc.content(second) != b"->" {
        return false;
    }
    doc.schild(statement, 2)
        .is_some_and(|third| settings.terminal_methods.contains(&doc.content(third)))
}

/// The blocks of an `if`, `given` or `when` statement: its children that
/// are neither tokens nor the condition. `Perl::Critic` dies if one of them
/// is not a block.
fn branch_blocks(doc: &Doc, statement: Id, condition: Class, what: &str) -> Result<Vec<Id>, Fatal> {
    let blocks: Vec<Id> = doc
        .schildren(statement)
        .into_iter()
        .filter(|&child| !doc.isa(child, condition) && !doc.class(child).is_token())
        .collect();
    if blocks.iter().any(|&b| !doc.isa(b, Class::StructureBlock)) {
        return Err(what.to_string());
    }
    Ok(blocks)
}

/// `_block_has_return`: the block's last statement returns, in every
/// branch if it is an `if` or a `given`.
fn block_has_return(settings: &Settings, doc: &Doc, block: Id) -> Result<bool, Fatal> {
    let Some(&last) = doc.schildren(block).last() else {
        return Ok(false);
    };
    // `_is_explicit_return`.
    let conditional = doc.isa(last, Class::Statement)
        && doc.schildren(last).into_iter().any(|child| {
            doc.isa(child, Class::Word)
                && matches!(
                    doc.content(child).as_slice(),
                    b"if" | b"unless" | b"for" | b"foreach"
                )
        });
    if !conditional && (is_return_or_goto(doc, last) || is_terminal_statement(settings, doc, last))
    {
        return Ok(true);
    }
    if is_given_when_return(settings, doc, last)? {
        return Ok(true);
    }
    // `_is_compound_return`.
    if !doc.isa(last, Class::StatementCompound) {
        return Ok(false);
    }
    let begins = doc.schild(last, 0).is_some_and(|begin| {
        doc.isa(begin, Class::Word) && matches!(doc.content(begin).as_slice(), b"if" | b"unless")
    });
    if !begins {
        return Ok(false);
    }
    let blocks = branch_blocks(
        doc,
        last,
        Class::StructureCondition,
        "Expected only conditions, blocks and tokens in the if statement",
    )?;
    for block in blocks {
        if !block_has_return(settings, doc, block)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `_is_given_when_return`: a `given` whose every `when` returns and which
/// has a `default`.
fn is_given_when_return(settings: &Settings, doc: &Doc, last: Id) -> Result<bool, Fatal> {
    if !doc.isa(last, Class::StatementGiven) {
        return Ok(false);
    }
    let begins = doc
        .schild(last, 0)
        .is_some_and(|begin| doc.isa(begin, Class::Word) && doc.content(begin) == b"given");
    if !begins {
        return Ok(false);
    }
    let blocks = branch_blocks(
        doc,
        last,
        Class::StructureGiven,
        "Expected only givens, blocks and tokens in the given statement",
    )?;
    if blocks.len() > 1 {
        return Err("Given statement should have no more than one block".to_string());
    }
    let Some(&block) = blocks.first() else {
        return Ok(false);
    };
    let mut have_default = false;
    for statement in doc.schildren(block) {
        if doc.isa(statement, Class::StatementWhen) {
            if doc
                .schild(statement, 0)
                .is_some_and(|first| doc.content(first) == b"default")
            {
                have_default = true;
            }
            // `_is_when_stmnt_with_return`.
            let inner = branch_blocks(
                doc,
                statement,
                Class::StructureWhen,
                "When statement should contain only tokens, conditions, and blocks",
            )?;
            if inner.len() > 1 {
                return Err("When statement should have no more than one block".to_string());
            }
            let Some(&inner) = inner.first() else {
                return Ok(false);
            };
            if !block_has_return(settings, doc, inner)? {
                return Ok(false);
            }
        } else {
            // `_is_suffix_when_with_return`.
            let suffix_when = doc.isa(statement, Class::Statement)
                && doc
                    .schildren(statement)
                    .into_iter()
                    .any(|child| doc.isa(child, Class::Word) && doc.content(child) == b"when");
            if !suffix_when
                || !(is_return_or_goto(doc, statement)
                    || is_terminal_statement(settings, doc, statement))
            {
                return Ok(false);
            }
        }
    }
    Ok(have_default)
}

/// `RequireFinalReturn`.
fn require_final_return(
    settings: &Settings,
    critic: &CriticDoc,
    elem: Id,
) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    if doc.isa(elem, Class::StatementScheduled) {
        return Ok(Vec::new());
    }
    let blocks: Vec<Id> = doc
        .schildren(elem)
        .into_iter()
        .filter(|&child| doc.isa(child, Class::StructureBlock))
        .collect();
    if blocks.len() > 1 {
        return Err("Subroutine should have no more than one block".to_string());
    }
    let Some(&block) = blocks.first() else {
        return Ok(Vec::new());
    };
    if doc.schildren(block).is_empty() || block_has_return(settings, doc, block)? {
        return Ok(Vec::new());
    }
    let name = doc.sub_name(elem);
    let description = if is_true(&name) {
        let mut d = b"Subroutine \"".to_vec();
        d.extend(&name);
        d.extend(b"\" does not end with \"return\"");
        d
    } else {
        b"Subroutine does not end with \"return\"".to_vec()
    };
    Ok(found(description, elem))
}

/// `ProhibitCommaSeparatedStatements`, without
/// `allow_last_statement_to_be_comma_separated_in_map_and_grep` (with it
/// the policy reports nothing, and the profile does not load it).
fn prohibit_comma_separated_statements(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    // `is_ppi_statement_subclass`: only a plain statement.
    if doc.class(elem) != Class::Statement {
        return Vec::new();
    }
    if let Some(parent) = doc.parent(elem) {
        if doc.isa(parent, Class::StructureConstructor) || doc.isa(parent, Class::StructureList) {
            return Vec::new();
        }
        // One statement in the parentheses: not a C-style loop.
        if doc.isa(parent, Class::StructureFor) && doc.schildren(parent).len() == 1 {
            return Vec::new();
        }
    }
    for child in doc.schildren(elem) {
        if doc.isa(child, Class::Word) {
            // `_succeeding_commas_are_list_element_separators`.
            let name = doc.content(child);
            if is_perl_builtin_with_zero_and_or_one_arguments(&name)
                && !is_perl_builtin_with_multiple_arguments(&name)
            {
                continue;
            }
            if doc
                .snext_sibling(child)
                .is_none_or(|sibling| !doc.isa(sibling, Class::StructureList))
            {
                return Vec::new();
            }
        } else if doc.isa(child, Class::Operator) && doc.content(child) == b"," {
            return found("Comma used to separate statements", elem);
        }
    }
    Vec::new()
}

/// `PPI::Node::scope`: the nodes that are a lexical scope.
fn is_scope(doc: &Doc, elem: Id) -> bool {
    elem == DOCUMENT
        || doc.isa(elem, Class::StructureBlock)
        || doc.isa(elem, Class::StatementCompound)
        || doc.isa(elem, Class::StatementGiven)
        || doc.isa(elem, Class::StatementWhen)
}

/// How `open` names its handle: `open my $fh`, `open $fh`, or a bareword
/// or glob.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lexical {
    Not,
    Local,
    NonLocal,
}

/// `_unwrap_block`: the lone element of a block around a handle.
fn unwrap_block(doc: &Doc, element: Id) -> Id {
    if !doc.isa(element, Class::StructureBlock) {
        return element;
    }
    let [child] = doc.schildren(element)[..] else {
        return element;
    };
    if !doc.isa(child, Class::Statement) {
        return child;
    }
    match doc.schildren(child)[..] {
        [grandchild] => grandchild,
        _ => element,
    }
}

/// `_get_opened_fh`: the handle `open`'s first argument names, as its
/// content.
fn opened_handle(doc: &Doc, arg: &Arg) -> Result<Option<(Lexical, Vec<u8>)>, Fatal> {
    let nodes = match arg {
        Arg::Nodes(Some(nodes)) => nodes,
        Arg::Nodes(None) => {
            return Err("Can't use an undefined value as an ARRAY reference".to_string());
        }
        Arg::Elem(_) => return Err("Not an ARRAY reference".to_string()),
    };
    let scalar = |node: &Node| node.content(doc).first() == Some(&b'$');
    match &nodes[..] {
        [my, symbol] => Ok((my.content(doc) == b"my"
            && symbol.isa(doc, Class::Symbol)
            && scalar(symbol))
        .then(|| (Lexical::Local, symbol.content(doc)))),
        [only] => {
            let argument = only
                .elem()
                .map_or_else(|| only.clone(), |id| Node::Elem(unwrap_block(doc, id)));
            let content = argument.content(doc);
            if argument.isa(doc, Class::Symbol) {
                return Ok(match content.first() {
                    Some(b'$') => Some((Lexical::NonLocal, content)),
                    Some(b'*') => Some((Lexical::Not, content)),
                    _ => None,
                });
            }
            Ok(
                (argument.isa(doc, Class::Word) && content == content.to_ascii_uppercase())
                    .then_some((Lexical::Not, content)),
            )
        }
        _ => Ok(None),
    }
}

/// `_get_scope`: the scope to look for the `close` in.
fn open_scope(doc: &Doc, elem: Id, lexical: Lexical, end_line: usize) -> Id {
    let mut scope = elem;
    while let Some(parent) = doc.parent(scope) {
        scope = parent;
        if !is_scope(doc, scope) {
            continue;
        }
        if lexical == Lexical::Local {
            return scope;
        }
        // A scope that reaches past the last legal line is big enough.
        let Some(last_line) = doc
            .children(scope)
            .last()
            .and_then(|&kid| doc.location(kid))
            .map(|l| l.line)
        else {
            return scope;
        };
        if last_line > end_line {
            return scope;
        }
    }
    scope
}

/// `RequireBriefOpen`: a `close` (or a `return`) within `lines` lines of
/// the `open`.
fn require_brief_open(
    settings: &Settings,
    critic: &CriticDoc,
    elem: Id,
) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    if !matches!(
        doc.content(elem).as_slice(),
        b"open" | b"CORE::open" | b"CORE::GLOBAL::open"
    ) || !is_function_call(doc, elem)
    {
        return Ok(Vec::new());
    }
    let open_args = parse_arg_list(doc, elem);
    if open_args.len() < 2 {
        return Ok(Vec::new());
    }
    let Some((lexical, handle)) = opened_handle(doc, &open_args[0])? else {
        return Ok(Vec::new());
    };
    let unstarred = |name: &[u8]| name.strip_prefix(b"*").unwrap_or(name).to_vec();
    if matches!(
        unstarred(&handle).as_slice(),
        b"STDIN" | b"STDOUT" | b"STDERR"
    ) {
        return Ok(Vec::new());
    }
    // `_find_close_invocations_or_return`.
    let Some(open) = doc.location(elem) else {
        return Ok(Vec::new());
    };
    let end_line = open.line + settings.brief_open_lines;
    let scope = open_scope(doc, elem, lexical, end_line);
    let closes = doc.find(scope, |d, candidate| {
        if d.isa(candidate, Class::StatementSub) {
            return None;
        }
        let at = d.location(candidate)?;
        if at.line < open.line || at.line == open.line && at.character <= open.character {
            return Some(false);
        }
        if at.line > end_line {
            return None;
        }
        Some(
            d.isa(candidate, Class::Word)
                && matches!(
                    d.content(candidate).as_slice(),
                    b"close" | b"CORE::close" | b"CORE::GLOBAL::close" | b"return"
                ),
        )
    });
    for close in closes {
        if is_function_call(doc, close) {
            let parameter = match parse_arg_list(doc, close).first() {
                Some(Arg::Nodes(Some(nodes))) => nodes.first().map(|n| n.content(doc)),
                Some(Arg::Elem(id)) => Some(doc.content(*id)),
                Some(Arg::Nodes(None)) | None => None,
            };
            if let Some(parameter) = parameter {
                if handle == parameter {
                    return Ok(Vec::new());
                }
                if (handle.starts_with(b"*") || parameter.starts_with(b"*"))
                    && unstarred(&handle) == unstarred(&parameter)
                {
                    return Ok(Vec::new());
                }
            }
        } else if lexical != Lexical::Not && is_method_call(doc, close) {
            let object = doc
                .sprevious_sibling(close)
                .and_then(|arrow| doc.sprevious_sibling(arrow));
            if object.is_some_and(|object| doc.content(object) == handle) {
                return Ok(Vec::new());
            }
        }
    }
    Ok(found(
        "Close filehandles as soon as possible after opening them..",
        elem,
    ))
}

/// `_is_anon_sub`: a block that is the body of an anonymous sub, its
/// attributes and prototype skipped.
fn is_anon_sub(doc: &Doc, block: Id) -> bool {
    let is_sub = |e: Id| doc.isa(e, Class::Word) && doc.content(e) == b"sub";
    let Some(mut prev) = doc.sprevious_sibling(block) else {
        return false;
    };
    if is_sub(prev) {
        return true;
    }
    while doc.isa(prev, Class::Attribute)
        || doc.isa(prev, Class::Operator) && doc.content(prev) == b":"
    {
        let Some(before) = doc.sprevious_sibling(prev) else {
            return false;
        };
        prev = before;
    }
    if doc.isa(prev, Class::Prototype) {
        let Some(before) = doc.sprevious_sibling(prev) else {
            return false;
        };
        prev = before;
    }
    is_sub(prev)
}

/// `_is_size_check`: `@_` compared or tested, not read.
fn is_size_check(doc: &Doc, magic: Id) -> bool {
    if doc.text(magic).first() != Some(&b'@') {
        return false;
    }
    let prev = doc.sprevious_sibling(magic);
    let next = doc.snext_sibling(magic);
    if prev.is_some() || next.is_some() {
        let before = prev.is_none_or(|p| {
            let content = doc.content(p);
            if doc.isa(p, Class::Operator) {
                matches!(
                    content.as_slice(),
                    b"&&"
                        | b"||"
                        | b"!"
                        | b"=="
                        | b"!="
                        | b">"
                        | b">="
                        | b"<"
                        | b"<="
                        | b"and"
                        | b"or"
                        | b"not"
                )
            } else {
                doc.isa(p, Class::Word) && matches!(content.as_slice(), b"if" | b"unless")
            }
        });
        let after = next.is_none_or(|n| {
            let content = doc.content(n);
            if doc.isa(n, Class::Operator) {
                matches!(
                    content.as_slice(),
                    b"&&" | b"||" | b"==" | b"!=" | b">" | b">=" | b"<" | b"<=" | b"and" | b"or"
                )
            } else {
                doc.isa(n, Class::StructureToken) && content == b";"
            }
        });
        if before && after {
            return true;
        }
    }
    // The first ancestor with a sibling: a condition's parentheses.
    let mut parent = magic;
    loop {
        let Some(up) = doc.parent(parent) else {
            return false;
        };
        parent = up;
        if doc.sprevious_sibling(parent).is_some() || doc.snext_sibling(parent).is_some() {
            break;
        }
    }
    doc.isa(parent, Class::StructureCondition)
}

/// `_is_unpack`: `... = @_;`, and with `allow_subscripts` `... = $_[0];`.
fn is_unpack(settings: &Settings, doc: &Doc, magic: Id) -> bool {
    let prev = doc.sprevious_sibling(magic);
    let mut next = doc.snext_sibling(magic);
    if let Some(subscript) = next.filter(|&n| doc.isa(n, Class::StructureSubscript)) {
        if !settings.arg_unpacking.allow_subscripts {
            return false;
        }
        next = doc.snext_sibling(subscript);
    }
    prev.is_some_and(|p| {
        doc.isa(p, Class::Operator)
            && matches!(
                doc.content(p).as_slice(),
                b"=" | b"**="
                    | b"+="
                    | b"-="
                    | b".="
                    | b"*="
                    | b"/="
                    | b"%="
                    | b"x="
                    | b"&="
                    | b"|="
                    | b"^="
                    | b"<<="
                    | b">>="
                    | b"&&="
                    | b"||="
                    | b"//="
            )
    }) && next.is_none_or(|n| doc.isa(n, Class::StructureToken) && doc.content(n) == b";")
}

/// `_is_delegation`: `@_` alone in the argument list of an allowed
/// subroutine (`$self->SUPER::foo(@_)`) or, with `allow_closures`, of a
/// code reference.
fn is_delegation(settings: &Settings, doc: &Doc, magic: Id) -> bool {
    if doc.content(magic) != b"@_" {
        return false;
    }
    let Some(expression) = doc.parent(magic) else {
        return false;
    };
    if !doc.isa(expression, Class::StatementExpression) || doc.schildren(expression).len() != 1 {
        return false;
    }
    let Some(list) = doc.parent(expression) else {
        return false;
    };
    if !doc.isa(list, Class::StructureList) || doc.schildren(list).len() != 1 {
        return false;
    }
    let Some(name) = doc.sprevious_sibling(list) else {
        return false;
    };
    let allowed = &settings.arg_unpacking.allow_delegation_to;
    let is_arrow = |e: Id| doc.isa(e, Class::Operator) && doc.content(e) == b"->";
    if doc.isa(name, Class::Word) {
        let content = doc.content(name);
        if allowed.contains(&content) {
            return true;
        }
        // `m/ \A ( .* ::) \w+ \z /smx`.
        let word = content.iter().rev().take_while(|&&c| is_word(c)).count();
        let namespace = &content[..content.len() - word];
        return word > 0 && namespace.ends_with(b"::") && allowed.contains(namespace);
    }
    if settings.arg_unpacking.allow_closures && is_arrow(name) {
        let mut prev = name;
        loop {
            let Some(before) = doc.sprevious_sibling(prev) else {
                return false;
            };
            prev = before;
            if !doc.isa(prev, Class::StructureSubscript) {
                break;
            }
        }
        return doc.isa(prev, Class::Symbol);
    }
    false
}

/// `RequireArgUnpacking`: `@_` is read only in the sub's first paragraph,
/// as `... = @_;`.
fn require_arg_unpacking(
    settings: &Settings,
    critic: &CriticDoc,
    elem: Id,
) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    let Some(block) = doc
        .schild(elem, -1)
        .filter(|&last| doc.isa(last, Class::StructureBlock))
    else {
        return Ok(Vec::new());
    };
    let statements = doc.schildren(block);
    if statements.is_empty()
        || settings.arg_unpacking.short_subroutine_statements >= statements.len()
    {
        return Ok(Vec::new());
    }
    let mut unpacking = true;
    for statement in statements {
        if !doc.class(statement).is_node() {
            return Err(format!(
                "Can't locate object method \"find\" via package \"{}\"",
                doc.class(statement).name()
            ));
        }
        // `_get_arg_symbols`: `@_` and `$_[0]`, nested subs apart.
        let magic: Vec<Id> = doc
            .find(statement, |d, e| {
                if d.isa(e, Class::Magic) {
                    return Some(true);
                }
                if d.isa(e, Class::StructureBlock)
                    && (d
                        .statement(e)
                        .is_some_and(|s| d.isa(s, Class::StatementSub))
                        || is_anon_sub(d, e))
                {
                    return None;
                }
                Some(false)
            })
            .into_iter()
            .filter(|&e| symbol_name(doc, e) == b"@_")
            .collect();
        let mut saw_unpack = false;
        for magic in magic {
            if is_size_check(doc, magic) {
                continue;
            }
            if unpacking && is_unpack(settings, doc, magic) {
                saw_unpack = true;
                continue;
            }
            let prev = doc.sprevious_sibling(magic);
            let cast = |sigil: &[u8]| {
                prev.is_some_and(|p| doc.isa(p, Class::Cast) && doc.content(p) == sigil)
            };
            // `print @$_[0] for ...`.
            let mut later =
                std::iter::successors(doc.snext_sibling(magic), |&s| doc.snext_sibling(s));
            if cast(b"@")
                && later.any(|s| {
                    doc.isa(s, Class::Word)
                        && matches!(doc.content(s).as_slice(), b"for" | b"foreach")
                })
            {
                continue;
            }
            // `$$_[0]` is `$_->[0]`, not `@_`.
            if doc.content(magic) == b"$_"
                && cast(b"$")
                && doc
                    .snext_sibling(magic)
                    .is_some_and(|n| doc.isa(n, Class::StructureSubscript))
            {
                continue;
            }
            if is_delegation(settings, doc, magic) {
                continue;
            }
            return Ok(found("Always unpack @_ first", elem));
        }
        if !saw_unpack {
            unpacking = false;
        }
    }
    Ok(Vec::new())
}

/// `RequireConsistentNewlines`: every newline of the file as it is on
/// disk is the file's first one (`\n`, `\r`, `\r\n` or `\r\r\n`).
fn require_consistent_newlines(critic: &CriticDoc) -> Vec<Found> {
    if !is_true(&critic.filename) {
        return Vec::new();
    }
    let source = &critic.source;
    let mut out = Vec::new();
    let mut first: Option<&[u8]> = None;
    let mut line = 1;
    let mut at = 0;
    // `m/\G([^\012\015]*)(\015{1,2}\012|[\012\015])/cgmxs`.
    while let Some(code) = source[at..].iter().position(|&c| c == b'\n' || c == b'\r') {
        let start = at + code;
        let rest = &source[start..];
        let length = if rest.starts_with(b"\r\r\n") {
            3
        } else if rest.starts_with(b"\r\n") {
            2
        } else {
            1
        };
        let newline = &rest[..length];
        let expected = *first.get_or_insert(newline);
        if newline != expected {
            out.push(Found {
                description: b"Use the same newline through the source".to_vec(),
                element: DOCUMENT,
                newline: Some(Newline {
                    line,
                    column: code,
                    content: newline.to_vec(),
                }),
                explanation: None,
            });
        }
        line += 1;
        at = start + length;
    }
    out
}

/// Perl's truth of a string.
fn is_true(s: &[u8]) -> bool {
    !s.is_empty() && s != b"0"
}

/// `RequireUseWarnings`.
fn require_use_warnings(settings: &Settings, critic: &CriticDoc) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    let version = critic.highest_explicit_perl_version()?;
    if version.is_some_and(|v| v < Version::decimal(5, 6) || v >= Version::decimal(5, 36)) {
        return Ok(Vec::new());
    }
    // The first file-scoped `use warnings`, or its equivalent.
    let warnings = doc.find_first(DOCUMENT, |d, e| {
        if !d.isa(e, Class::StatementInclude)
            || d.include_type(e).as_deref() != Some(b"use")
            || d.parent(e) != Some(DOCUMENT)
        {
            return Some(false);
        }
        let pragma = d.include_pragma(e);
        if is_true(&pragma) {
            return Some(settings.equivalent_modules.contains(&pragma));
        }
        let module = d.include_module(e);
        Some(is_true(&module) && settings.equivalent_modules.contains(&module))
    });
    let warnings_line = warnings.and_then(|w| doc.location(w)).map(|l| l.line);
    let mut out = Vec::new();
    for &statement in critic.find(Class::Statement) {
        let class = doc.class(statement);
        if class.isa(Class::StatementPackage) || class.isa(Class::StatementInclude) {
            continue;
        }
        if class.isa(Class::StatementEnd) || class.isa(Class::StatementData) {
            break;
        }
        let line = doc.location(statement).map_or(0, |l| l.line);
        if warnings_line.is_none_or(|w| line < w) {
            out.extend(found("Code before warnings are enabled", statement));
        }
    }
    Ok(out)
}

/// `_extract_potential_categories`: the words of a `no warnings`
/// statement, those of its lists and quotes included.
fn potential_categories(doc: &Doc, elem: Id, words: &mut Vec<Vec<u8>>) {
    for child in doc.schildren(elem) {
        let class = doc.class(child);
        if class.isa(Class::Word) {
            words.push(doc.content(child));
        } else if class.isa(Class::QuoteLikeWords) {
            words.extend(doc.words_literal(child));
        } else if class.isa(Class::Quote) {
            words.push(doc.quote_string(child));
        } else if class.is_node() {
            potential_categories(doc, child, words);
        }
    }
}

/// `ProhibitNoWarnings`.
fn prohibit_no_warnings(
    settings: &Settings,
    critic: &CriticDoc,
    elem: Id,
) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    if doc.include_type(elem).as_deref() != Some(b"no") || doc.include_pragma(elem) != b"warnings" {
        return Ok(Vec::new());
    }
    let mut words = Vec::new();
    potential_categories(doc, elem, &mut words);
    if words.len() < 2 || words[0] != b"no" || words[1] != b"warnings" {
        return Err("'no warnings' word list did not begin with qw{ no warnings }".to_string());
    }
    let categories = &words[2..];
    if settings.no_warnings.with_category_restriction && !categories.is_empty() {
        return Ok(Vec::new());
    }
    if !categories.is_empty()
        && categories
            .iter()
            .all(|c| settings.no_warnings.allow.contains(c))
    {
        return Ok(Vec::new());
    }
    Ok(found("Warnings disabled", elem))
}

/// `RequireExplicitPackage`.
fn require_explicit_package(settings: &Settings, critic: &CriticDoc) -> Vec<Found> {
    let doc = &critic.doc;
    // `prepare_to_scan_document`.
    if settings.explicit_package.exempt_scripts && !critic.is_module() {
        return Vec::new();
    }
    let package_line = critic
        .find(Class::StatementPackage)
        .first()
        .and_then(|&p| doc.location(p))
        .map(|l| l.line);
    let mut out = Vec::new();
    for &statement in critic.find(Class::Statement) {
        let class = doc.class(statement);
        if class.isa(Class::StatementPackage) {
            continue;
        }
        if class.isa(Class::StatementInclude) {
            let module = doc.include_module(statement);
            if is_true(&module) {
                if settings.explicit_package.allow_import_of.contains(&module) {
                    continue;
                }
            } else if is_true(&doc.include_version(statement)) {
                continue;
            }
        }
        let line = doc.location(statement).map_or(0, |l| l.line);
        if package_line.is_none_or(|p| line < p) {
            out.extend(found("Code not contained in explicit package", statement));
        }
    }
    out
}

/// `ProhibitUnreachableCode`: the statements after an unconditional
/// `die`, `exit`, `croak`, `confess` or break statement.
fn prohibit_unreachable_code(critic: &CriticDoc, elem: Id) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    let Some(statement) = doc.statement(elem) else {
        return Ok(Vec::new());
    };
    let terminal = matches!(
        doc.content(elem).as_slice(),
        b"die" | b"exit" | b"croak" | b"confess"
    );
    if !terminal && !doc.isa(statement, Class::StatementBreak) {
        return Ok(Vec::new());
    }
    if !is_function_call(doc, elem) {
        return Ok(Vec::new());
    }
    for child in doc.schildren(statement) {
        let content = doc.content(child);
        if doc.isa(child, Class::Operator)
            && matches!(
                content.as_slice(),
                b"&&" | b"||" | b"//" | b"and" | b"or" | b"err" | b"?"
            )
        {
            return Ok(Vec::new());
        }
        if doc.isa(child, Class::Word)
            && matches!(
                content.as_slice(),
                b"if" | b"unless" | b"foreach" | b"while" | b"until" | b"for"
            )
        {
            return Ok(Vec::new());
        }
    }
    let mut out = Vec::new();
    let mut next = doc.snext_sibling(statement);
    while let Some(sibling) = next {
        next = doc.snext_sibling(sibling);
        let class = doc.class(sibling);
        if !class.is_node() {
            return Err(format!(
                "Can't locate object method \"schildren\" via package \"{}\"",
                class.name()
            ));
        }
        if doc
            .schild(sibling, 0)
            .is_some_and(|first| doc.isa(first, Class::Label))
        {
            break;
        }
        if class.isa(Class::StatementSub)
            || class.isa(Class::StatementEnd)
            || class.isa(Class::StatementData)
            || class.isa(Class::StatementPackage)
        {
            continue;
        }
        if class.isa(Class::StatementInclude)
            && doc.include_type(sibling).as_deref() != Some(b"require")
        {
            continue;
        }
        if class.isa(Class::StatementVariable)
            && doc.declaration_type(sibling, true).as_deref() == Some(b"our")
        {
            continue;
        }
        out.extend(found("Unreachable code", sibling));
    }
    Ok(out)
}

/// `$arg->[0] eq $word` (Perl dies for an argument that is not a list).
fn first_is(doc: &Doc, arg: &Arg, word: &[u8]) -> Result<bool, Fatal> {
    Ok(arg.first()?.is_some_and(|n| n.content(doc) == word))
}

/// `_string_eval_is_an_include`. A string PPI cannot parse leaves Perl
/// calling a method on undef: the policy dies.
fn string_eval_is_an_include(doc: &Doc, argument: Id) -> Result<bool, Fatal> {
    if !doc.isa(argument, Class::Quote) {
        return Ok(false);
    }
    let string = doc.quote_string(argument);
    let sub = parse(&string, b"")
        .map_err(|_| "Can't call method \"schildren\" on an undefined value".to_string())?;
    Ok(string_eval_statements_are_an_include(doc, argument, &sub))
}

fn string_eval_statements_are_an_include(doc: &Doc, argument: Id, sub: &Doc) -> bool {
    let statements = sub.schildren(DOCUMENT);
    if statements.len() > 3 {
        return false;
    }
    // ^(?:PPI::Statement::Package,)?PPI::Statement::Include(?:,PPI::Statement)?$
    // over the classes joined with commas: unanchored inside the names.
    let structure: Vec<&str> = statements.iter().map(|&s| sub.class(s).name()).collect();
    let joined = structure.join(",");
    let re = regex::Regex::new(
        r"^(?:PPI::Statement::Package,)?PPI::Statement::Include(?:,PPI::Statement)?$",
    )
    .expect("valid regex");
    if !re.is_match(&joined) {
        return false;
    }
    let is_q = matches!(
        doc.class(argument),
        Class::QuoteSingle | Class::QuoteLiteral | Class::Prototype
    );
    for statement in statements {
        let class = sub.class(statement);
        if class.isa(Class::StatementPackage) {
            if sub.parent(statement) != Some(DOCUMENT) {
                return false;
            }
        } else if class.isa(Class::StatementInclude) {
            if sub.include_type(statement).as_deref() == Some(b"no") {
                return false;
            }
            if is_q
                && !sub
                    .find(statement, |d, e| Some(d.isa(e, Class::Symbol)))
                    .is_empty()
            {
                return false;
            }
        } else {
            let components = sub.schildren(statement);
            if components.len() > 2 || !sub.isa(components[0], Class::Number) {
                return false;
            }
            if components.len() == 2 && sub.content(components[1]) != b";" {
                return false;
            }
        }
    }
    true
}

/// `_has_topic_side_effect`.
fn has_topic_side_effect(doc: &Doc, node: Id) -> Result<bool, Fatal> {
    let tokens = doc.find(node, |d, e| Some(d.isa(e, Class::Token)));
    for elem in tokens {
        if !doc.significant(elem) {
            continue;
        }
        if is_assignment_to_topic(doc, elem)
            || is_topic_mutating_regex(doc, elem)?
            || is_topic_mutating_func(doc, elem)
            || is_topic_mutating_substr(doc, elem)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn is_topic(doc: &Doc, elem: Option<Id>) -> bool {
    elem.is_some_and(|e| doc.isa(e, Class::Magic) && doc.text(e) == b"$_")
}

fn is_assignment_to_topic(doc: &Doc, elem: Id) -> bool {
    if !is_topic(doc, Some(elem)) {
        return false;
    }
    if let Some(sib) = doc.snext_sibling(elem)
        && doc.isa(sib, Class::Operator)
        && matches!(
            doc.content(sib).as_slice(),
            b"=" | b"*="
                | b"/="
                | b"+="
                | b"-="
                | b"%="
                | b"**="
                | b"x="
                | b".="
                | b"&="
                | b"|="
                | b"^="
                | b"&&="
                | b"||="
                | b"<<="
                | b">>="
                | b"//="
                | b"++"
                | b"--"
        )
    {
        return true;
    }
    doc.sprevious_sibling(elem).is_some_and(|psib| {
        doc.isa(psib, Class::Operator) && matches!(doc.content(psib).as_slice(), b"++" | b"--")
    })
}

fn is_topic_mutating_regex(doc: &Doc, elem: Id) -> Result<bool, Fatal> {
    let substitute = doc.isa(elem, Class::RegexpSubstitute);
    let transliterate = doc.isa(elem, Class::RegexpTransliterate);
    if !substitute && !transliterate {
        return Ok(false);
    }
    let modifiers = doc.modifiers(elem);
    if transliterate {
        let subs = doc.section_content(elem, 1).unwrap_or_default();
        if modifiers.contains(&b'r') {
            return Ok(false);
        }
        if subs.is_empty() {
            if !modifiers.contains(&b'd') && !modifiers.contains(&b's') {
                return Ok(false);
            }
        } else if doc.section_content(elem, 0).unwrap_or_default() == subs
            && !modifiers.contains(&b'c')
            && !modifiers.contains(&b's')
        {
            return Ok(false);
        }
    }
    // PPIx::Regexp's `modifier_asserted('r')`: a one-letter modifier is
    // asserted when it occurs exactly once among the trailing modifiers.
    if substitute {
        let content = doc.text(elem);
        let trailing = content.iter().rev().take_while(|c| c.is_ascii_alphabetic());
        if trailing.filter(|&&c| c == b'r').count() == 1 {
            return Ok(false);
        }
    }
    let Some(prevsib) = doc.sprevious_sibling(elem) else {
        return Ok(true);
    };
    if !matches!(doc.content(prevsib).as_slice(), b"=~" | b"!~") {
        return Ok(true);
    }
    // `_is_topic` calls `isa` on what is before the binding operator,
    // which is '' when nothing is: Perl dies.
    let Some(bound_to) = doc.sprevious_sibling(prevsib) else {
        return Err("Can't call method \"isa\" without a package or object reference".to_string());
    };
    Ok(is_topic(doc, Some(bound_to)))
}

fn is_topic_mutating_func(doc: &Doc, elem: Id) -> bool {
    if !doc.isa(elem, Class::Word) {
        return false;
    }
    let content = doc.text(elem);
    if !matches!(content, b"chop" | b"chomp" | b"undef") || !is_function_call(doc, elem) {
        return false;
    }
    first_arg(doc, elem).map_or_else(|| content != b"undef", |first| is_topic(doc, Some(first)))
}

fn is_topic_mutating_substr(doc: &Doc, elem: Id) -> Result<bool, Fatal> {
    if doc.content(elem) != b"substr" || !is_function_call(doc, elem) {
        return Ok(false);
    }
    let args = parse_arg_list(doc, elem);
    if args.len() < 4 {
        return Ok(false);
    }
    Ok(is_topic(
        doc,
        args[0].first()?.and_then(super::utils::Node::elem),
    ))
}

/// `_get_argument_string`.
fn argument_string(doc: &Doc, arg: &Arg) -> Option<Vec<u8>> {
    let Arg::Nodes(Some(nodes)) = arg else {
        return None;
    };
    if nodes.len() != 1 {
        return None;
    }
    nodes[0]
        .isa(doc, Class::Quote)
        .then(|| nodes[0].string(doc))
}

/// `$string =~ s/ [+]? (?: < | >{1,2} ) //smx`: the first mode marker.
fn strip_open_mode(s: &[u8]) -> Vec<u8> {
    for i in 0..s.len() {
        let mut j = i;
        if s[j] == b'+' {
            j += 1;
        }
        let len = match s.get(j) {
            Some(b'<') => 1,
            Some(b'>') => {
                if s.get(j + 1) == Some(&b'>') {
                    2
                } else {
                    1
                }
            }
            _ => 0,
        };
        if len > 0 {
            let mut out = s[..i].to_vec();
            out.extend_from_slice(&s[j + len..]);
            return out;
        }
    }
    s.to_vec()
}

/// `m/ (?: \A | : ) utf8 \b /smxi`.
fn mentions_utf8_layer(s: &[u8]) -> bool {
    let lower = s.to_ascii_lowercase();
    (0..lower.len()).any(|i| {
        (i == 0 || lower[i - 1] == b':')
            && lower[i..].starts_with(b"utf8")
            && lower.get(i + 4).is_none_or(|&c| !is_word(c))
    })
}

/// `\A [+-]? (?: 0+ _* )+ [1-9]`.
fn has_leading_zero(s: &[u8]) -> bool {
    let s = s
        .strip_prefix(b"+")
        .or_else(|| s.strip_prefix(b"-"))
        .unwrap_or(s);
    if s.first() != Some(&b'0') {
        return false;
    }
    let rest = s.iter().skip_while(|&&c| c == b'0' || c == b'_');
    rest.clone()
        .next()
        .is_some_and(|&c| (b'1'..=b'9').contains(&c))
}

/// The exemptions of `ProhibitLeadingZeros`: a mode argument of chmod,
/// umask, mkdir, mkfifo, dbmopen or sysopen.
fn is_permission_argument(doc: &Doc, elem: Id) -> bool {
    let previous = |e: Id| -> Option<Id> {
        let mut token = doc.previous_token(e);
        while let Some(t) = token {
            if doc.significant(t) && !matches!(doc.text(t), b"(" | b")") {
                break;
            }
            token = doc.previous_token(t);
        }
        token
    };
    let content = |e: Id| doc.content(e);
    // chmod / umask.
    if previous(elem).is_some_and(|p| matches!(content(p).as_slice(), b"chmod" | b"umask")) {
        return true;
    }
    // mkdir / mkfifo: second argument.
    let second_of = |names: &[&[u8]]| -> bool {
        let Some(p) = previous(elem) else {
            return false;
        };
        if content(p) != b"," {
            return false;
        }
        let Some(p) = previous(p) else { return false };
        let Some(p) = previous(p) else { return false };
        names.contains(&content(p).as_slice())
    };
    if second_of(&[b"mkdir"]) || second_of(&[b"mkfifo", b"POSIX::mkfifo"]) {
        return true;
    }
    // dbmopen: third argument.
    let third_of_dbmopen = || -> bool {
        let Some(p) = previous(elem) else {
            return false;
        };
        if content(p) != b"," {
            return false;
        }
        let Some(p) = previous(p) else { return false };
        let Some(p) = previous(p) else { return false };
        if content(p) != b"," {
            return false;
        }
        let Some(p) = previous(p) else { return false };
        let Some(p) = previous(p) else { return false };
        content(p) == b"dbmopen"
    };
    if third_of_dbmopen() {
        return true;
    }
    // sysopen: fourth argument.
    let fourth_of_sysopen = || -> bool {
        let Some(p) = previous(elem) else {
            return false;
        };
        if content(p) != b"," {
            return false;
        }
        let mut p = previous(p);
        while let Some(t) = p {
            if content(t) == b"," {
                break;
            }
            p = previous(t);
        }
        let Some(p) = p else { return false };
        if content(p) != b"," {
            return false;
        }
        let Some(p) = previous(p) else { return false };
        let Some(p) = previous(p) else { return false };
        if content(p) != b"," {
            return false;
        }
        let Some(p) = previous(p) else { return false };
        let Some(mut p) = previous(p) else {
            return false;
        };
        if content(p) == b"my" {
            let Some(q) = previous(p) else { return false };
            p = q;
        }
        content(p) == b"sysopen"
    };
    fourth_of_sysopen()
}

/// `RequireFilenameMatchesPackage`'s `violates`.
fn filename_matches_package(critic: &CriticDoc) -> Vec<Found> {
    let doc = &critic.doc;
    let Some(&package) = critic.find(Class::StatementPackage).first() else {
        return Vec::new();
    };
    let namespace = doc.package_namespace(package);
    if namespace == b"main" {
        return Vec::new();
    }
    let mut pkg_parts = split_package(&namespace);
    let filename = doc
        .location(package)
        .map(|l| doc.files[l.logical_file].clone())
        .filter(|f| !f.is_empty() && f != b"0")
        .unwrap_or_else(|| critic.filename.clone());
    if filename.is_empty() || filename == b"0" {
        return Vec::new();
    }
    let (dirs, file) = filename.iter().rposition(|&c| c == b'/').map_or_else(
        || (&b""[..], &filename[..]),
        |slash| (&filename[..=slash], &filename[slash + 1..]),
    );
    let stem = strip_extension(file);
    let mut path_parts: Vec<Vec<u8>> = dirs
        .split(|&c| c == b'/')
        .map(<[u8]>::to_vec)
        .chain(std::iter::once(stem))
        .filter(|p| !p.is_empty())
        .collect();
    let mut matched_any = false;
    while let (Some(pkg_part), Some(path_part)) =
        (pkg_parts.last().cloned(), path_parts.last().cloned())
    {
        pkg_parts.pop();
        path_parts.pop();
        if pkg_part == path_part {
            matched_any = true;
            continue;
        }
        if path_part.iter().any(|&c| !is_word(c)) {
            break;
        }
        return found("Package declaration must match filename", package);
    }
    if matched_any {
        return Vec::new();
    }
    found("Package declaration must match filename", package)
}

/// `split m/(?:\'|::)/xms` (trailing empty fields dropped).
fn split_package(namespace: &[u8]) -> Vec<Vec<u8>> {
    let mut parts = Vec::new();
    let mut current = Vec::new();
    let mut i = 0;
    while i < namespace.len() {
        if namespace[i] == b'\'' {
            parts.push(std::mem::take(&mut current));
            i += 1;
        } else if namespace[i..].starts_with(b"::") {
            parts.push(std::mem::take(&mut current));
            i += 2;
        } else {
            current.push(namespace[i]);
            i += 1;
        }
    }
    parts.push(current);
    while parts.last().is_some_and(Vec::is_empty) {
        parts.pop();
    }
    parts
}

/// `s/ [.] \w+ \z //xms`.
fn strip_extension(file: &[u8]) -> Vec<u8> {
    let word = file.iter().rev().take_while(|&&c| is_word(c)).count();
    if word > 0 && file.len() > word && file[file.len() - word - 1] == b'.' {
        return file[..file.len() - word - 1].to_vec();
    }
    file.to_vec()
}

/// `RequireUseStrict`'s `violates`.
fn require_use_strict(settings: &Settings, critic: &CriticDoc) -> Vec<Found> {
    let doc = &critic.doc;
    // A version that version.pm dies on ends the search: PPI's
    // `find_first` returns undef from its `eval`.
    let mut failed = false;
    let strict = doc.find_first(DOCUMENT, |d, e| {
        if !d.isa(e, Class::StatementInclude) || d.include_type(e).as_deref() != Some(b"use") {
            return Some(false);
        }
        if d.parent(e) != Some(DOCUMENT) {
            return Some(false);
        }
        let pragma = d.include_pragma(e);
        if !pragma.is_empty() && pragma != b"0" {
            return Some(settings.equivalent_modules.contains(&pragma));
        }
        let module = d.include_module(e);
        if !module.is_empty() && module != b"0" {
            return Some(settings.equivalent_modules.contains(&module));
        }
        let mut version = d.include_version(e);
        if !version.is_empty() && version != b"0" {
            // `tr/././ > 1`: two or more dots.
            if version.first() != Some(&b'v') && version.split(|&c| c == b'.').count() > 2 {
                version.insert(0, b'v');
            }
            if let Some(v) = Version::parse(&version) {
                return Some(v >= Version::dotted(&[5, 11, 0]));
            }
            failed = true;
            return Some(true);
        }
        Some(false)
    });
    let strict = strict.filter(|_| !failed);
    let strict_line = strict.and_then(|s| doc.location(s)).map(|l| l.line);
    let mut out = Vec::new();
    for &statement in critic.find(Class::Statement) {
        let class = doc.class(statement);
        if class.isa(Class::StatementPackage) || class.isa(Class::StatementInclude) {
            continue;
        }
        if class.isa(Class::StatementEnd) || class.isa(Class::StatementData) {
            break;
        }
        let line = doc.location(statement).map_or(0, |l| l.line);
        if strict_line.is_none_or(|s| line < s) {
            out.extend(found("Code before strictures are enabled", statement));
        }
    }
    out
}
