//! A checkstyle configuration (`checkstyle.xml`), read as checkstyle's
//! `ConfigurationLoader` reads it and set up as `Checker`, `TreeWalker` and
//! the modules' `AutomaticBean` setters do: `severity` and `tabWidth` pass
//! from parent to child unless a module sets its own, properties are
//! validated against what each module has, and `<message>` overrides
//! replace a key's text.
//!
//! Only the modules this port implements are accepted; any other module,
//! and any property whose effect is not reproduced, is an error naming it.

use std::collections::{HashMap, HashSet};

use anyhow::{Result, anyhow, bail};
use regex::Regex;
use xmlparser::{ElementEnd, Token, Tokenizer};

use super::message::{Severity, validate_pattern};

/// The checks implemented here.
#[derive(Debug)]
pub enum CheckKind {
    ArrayTypeStyle {
        java_style: bool,
    },
    CovariantEquals,
    DefaultComesLast {
        skip_if_last_and_shared_with_case: bool,
    },
    EmptyStatement,
    EqualsHashCode,
    FallThrough {
        check_last_case_group: bool,
        relief_pattern: Regex,
    },
    ModifiedControlVariable {
        skip_enhanced_for_loop_variable: bool,
    },
    OneStatementPerLine {
        treat_try_resources_as_statement: bool,
    },
    RedundantImport,
    SimplifyBooleanExpression,
    SimplifyBooleanReturn,
    StringLiteralEquality,
    UnusedImports {
        process_javadoc: bool,
    },
    UpperEll,
    InnerAssignment,
    MissingSwitchDefault,
    MultipleVariableDeclarations,
    /// `format` is searched for in the class name; `extended_class_name_format`
    /// has to match the whole name of the class it extends.
    MutableException {
        format: Regex,
        extended_class_name_format: Regex,
    },
    NoClone,
    NoFinalizer,
    OneTopLevelClass,
    OuterTypeFilename,
    /// `option`: `statement` (true) or `text`.
    EmptyBlock {
        statement: bool,
    },
    EmptyCatchBlock {
        exception_variable_name: Regex,
        comment_format: Regex,
    },
    FinalClass,
    IllegalThrows {
        illegal_class_names: HashSet<String>,
        ignored_method_names: HashSet<String>,
        ignore_overridden_methods: bool,
    },
    ModifierOrder,
    UnnecessarySemicolonAfterTypeMemberDeclaration,
    IllegalCatch {
        illegal_class_names: HashSet<String>,
    },
    DeclarationOrder {
        ignore_constructors: bool,
        ignore_modifiers: bool,
    },
    UnnecessaryParentheses,
    SuppressWarningsHolder,
    /// The naming checks that test one identifier against `format`
    /// (`AbstractNameCheck`'s subclasses); `pattern` is the format's text,
    /// which the message quotes.
    Name {
        check: NameCheck,
        format: Regex,
        pattern: String,
    },
    PackageName {
        format: Regex,
        pattern: String,
    },
    SuperClone,
    SuperFinalize,
    AvoidNestedBlocks {
        allow_in_switch_case: bool,
    },
    UnnecessarySemicolonInEnumeration,
    UnnecessarySemicolonInTryWithResources {
        allow_when_no_brace_after_semicolon: bool,
    },
    UnnecessarySemicolonAfterOuterTypeDeclaration,
    InterfaceIsType {
        allow_marker_interfaces: bool,
    },
    NestedForDepth {
        max: i32,
    },
    NestedIfDepth {
        max: i32,
    },
    NestedTryDepth {
        max: i32,
    },
    AvoidDoubleBraceInitialization,
}

/// Which access levels a naming check applies to: `applyToPublic`, ...
/// of `AbstractAccessControlNameCheck`, or `ParameterNameCheck`'s
/// `accessModifiers`.
#[derive(Debug, Clone, Copy)]
pub struct Access(u8);

impl Access {
    pub const PUBLIC: u8 = 1;
    pub const PROTECTED: u8 = 2;
    pub const PACKAGE: u8 = 4;
    pub const PRIVATE: u8 = 8;
    const ALL: Self = Self(Self::PUBLIC | Self::PROTECTED | Self::PACKAGE | Self::PRIVATE);

    /// The level (one of the constants) is allowed.
    pub const fn allows(self, level: u8) -> bool {
        self.0 & level != 0
    }
}

/// The `AbstractNameCheck` subclasses.
#[derive(Debug)]
pub enum NameCheck {
    CatchParameter,
    ClassTypeParameter,
    Constant(Access),
    InterfaceTypeParameter,
    LambdaParameter,
    LocalFinalVariable,
    LocalVariable {
        allow_one_char_var_in_for_loop: bool,
    },
    Member(Access),
    Method {
        access: Access,
        allow_class_name: bool,
    },
    MethodTypeParameter,
    Parameter {
        ignore_overridden: bool,
        access_modifiers: Access,
    },
    PatternVariable,
    RecordTypeParameter,
    StaticVariable(Access),
    Type(Access),
}

impl NameCheck {
    pub const fn name(&self) -> &'static str {
        match self {
            Self::CatchParameter => "CatchParameterName",
            Self::ClassTypeParameter => "ClassTypeParameterName",
            Self::Constant(_) => "ConstantName",
            Self::InterfaceTypeParameter => "InterfaceTypeParameterName",
            Self::LambdaParameter => "LambdaParameterName",
            Self::LocalFinalVariable => "LocalFinalVariableName",
            Self::LocalVariable { .. } => "LocalVariableName",
            Self::Member(_) => "MemberName",
            Self::Method { .. } => "MethodName",
            Self::MethodTypeParameter => "MethodTypeParameterName",
            Self::Parameter { .. } => "ParameterName",
            Self::PatternVariable => "PatternVariableName",
            Self::RecordTypeParameter => "RecordTypeParameterName",
            Self::StaticVariable(_) => "StaticVariableName",
            Self::Type(_) => "TypeName",
        }
    }
}

/// The `TreeWalker` checks by name, with their package.
const CHECKS: &[(&str, &str)] = &[
    ("ArrayTypeStyle", "checks"),
    ("AvoidDoubleBraceInitialization", "checks.coding"),
    ("AvoidNestedBlocks", "checks.blocks"),
    ("CatchParameterName", "checks.naming"),
    ("ClassTypeParameterName", "checks.naming"),
    ("ConstantName", "checks.naming"),
    ("InterfaceIsType", "checks.design"),
    ("InterfaceTypeParameterName", "checks.naming"),
    ("LambdaParameterName", "checks.naming"),
    ("LocalFinalVariableName", "checks.naming"),
    ("LocalVariableName", "checks.naming"),
    ("MemberName", "checks.naming"),
    ("MethodName", "checks.naming"),
    ("MethodTypeParameterName", "checks.naming"),
    ("NestedForDepth", "checks.coding"),
    ("NestedIfDepth", "checks.coding"),
    ("NestedTryDepth", "checks.coding"),
    ("PackageName", "checks.naming"),
    ("ParameterName", "checks.naming"),
    ("PatternVariableName", "checks.naming"),
    ("RecordTypeParameterName", "checks.naming"),
    ("StaticVariableName", "checks.naming"),
    ("SuperClone", "checks.coding"),
    ("SuperFinalize", "checks.coding"),
    ("TypeName", "checks.naming"),
    (
        "UnnecessarySemicolonAfterOuterTypeDeclaration",
        "checks.coding",
    ),
    ("UnnecessarySemicolonInEnumeration", "checks.coding"),
    ("UnnecessarySemicolonInTryWithResources", "checks.coding"),
    ("CovariantEquals", "checks.coding"),
    ("DeclarationOrder", "checks.coding"),
    ("DefaultComesLast", "checks.coding"),
    ("EmptyBlock", "checks.blocks"),
    ("EmptyCatchBlock", "checks.blocks"),
    ("EmptyStatement", "checks.coding"),
    ("EqualsHashCode", "checks.coding"),
    ("FallThrough", "checks.coding"),
    ("FinalClass", "checks.design"),
    ("IllegalCatch", "checks.coding"),
    ("IllegalThrows", "checks.coding"),
    ("InnerAssignment", "checks.coding"),
    ("MissingSwitchDefault", "checks.coding"),
    ("ModifiedControlVariable", "checks.coding"),
    ("ModifierOrder", "checks.modifier"),
    ("MultipleVariableDeclarations", "checks.coding"),
    ("MutableException", "checks.design"),
    ("NoClone", "checks.coding"),
    ("NoFinalizer", "checks.coding"),
    ("OneTopLevelClass", "checks.design"),
    ("OneStatementPerLine", "checks.coding"),
    ("OuterTypeFilename", "checks"),
    ("RedundantImport", "checks.imports"),
    ("SimplifyBooleanExpression", "checks.coding"),
    ("SimplifyBooleanReturn", "checks.coding"),
    ("StringLiteralEquality", "checks.coding"),
    ("SuppressWarningsHolder", "checks"),
    (
        "UnnecessarySemicolonAfterTypeMemberDeclaration",
        "checks.coding",
    ),
    ("UnnecessaryParentheses", "checks.coding"),
    ("UnusedImports", "checks.imports"),
    ("UpperEll", "checks"),
];

impl CheckKind {
    /// The class name without `Check`, as messages are tagged.
    pub const fn name(&self) -> &'static str {
        match self {
            Self::ArrayTypeStyle { .. } => "ArrayTypeStyle",
            Self::CovariantEquals => "CovariantEquals",
            Self::DefaultComesLast { .. } => "DefaultComesLast",
            Self::EmptyStatement => "EmptyStatement",
            Self::EqualsHashCode => "EqualsHashCode",
            Self::FallThrough { .. } => "FallThrough",
            Self::ModifiedControlVariable { .. } => "ModifiedControlVariable",
            Self::OneStatementPerLine { .. } => "OneStatementPerLine",
            Self::RedundantImport => "RedundantImport",
            Self::SimplifyBooleanExpression => "SimplifyBooleanExpression",
            Self::SimplifyBooleanReturn => "SimplifyBooleanReturn",
            Self::StringLiteralEquality => "StringLiteralEquality",
            Self::UnusedImports { .. } => "UnusedImports",
            Self::UpperEll => "UpperEll",
            Self::InnerAssignment => "InnerAssignment",
            Self::MissingSwitchDefault => "MissingSwitchDefault",
            Self::MultipleVariableDeclarations => "MultipleVariableDeclarations",
            Self::MutableException { .. } => "MutableException",
            Self::NoClone => "NoClone",
            Self::NoFinalizer => "NoFinalizer",
            Self::OneTopLevelClass => "OneTopLevelClass",
            Self::OuterTypeFilename => "OuterTypeFilename",
            Self::EmptyBlock { .. } => "EmptyBlock",
            Self::EmptyCatchBlock { .. } => "EmptyCatchBlock",
            Self::FinalClass => "FinalClass",
            Self::IllegalThrows { .. } => "IllegalThrows",
            Self::ModifierOrder => "ModifierOrder",
            Self::UnnecessarySemicolonAfterTypeMemberDeclaration => {
                "UnnecessarySemicolonAfterTypeMemberDeclaration"
            }
            Self::IllegalCatch { .. } => "IllegalCatch",
            Self::DeclarationOrder { .. } => "DeclarationOrder",
            Self::UnnecessaryParentheses => "UnnecessaryParentheses",
            Self::SuppressWarningsHolder => "SuppressWarningsHolder",
            Self::Name { check, .. } => check.name(),
            Self::PackageName { .. } => "PackageName",
            Self::SuperClone => "SuperClone",
            Self::SuperFinalize => "SuperFinalize",
            Self::AvoidNestedBlocks { .. } => "AvoidNestedBlocks",
            Self::UnnecessarySemicolonInEnumeration => "UnnecessarySemicolonInEnumeration",
            Self::UnnecessarySemicolonInTryWithResources { .. } => {
                "UnnecessarySemicolonInTryWithResources"
            }
            Self::UnnecessarySemicolonAfterOuterTypeDeclaration => {
                "UnnecessarySemicolonAfterOuterTypeDeclaration"
            }
            Self::InterfaceIsType { .. } => "InterfaceIsType",
            Self::NestedForDepth { .. } => "NestedForDepth",
            Self::NestedIfDepth { .. } => "NestedIfDepth",
            Self::NestedTryDepth { .. } => "NestedTryDepth",
            Self::AvoidDoubleBraceInitialization => "AvoidDoubleBraceInitialization",
        }
    }
}

/// What every module has: `severity`, `id`, `tabWidth`, `<message>`s.
#[derive(Debug, Clone)]
pub struct Common {
    pub severity: Severity,
    pub id: Option<String>,
    pub tab_width: i32,
    pub messages: HashMap<String, String>,
}

#[derive(Debug)]
pub struct CheckModule {
    pub common: Common,
    pub kind: CheckKind,
}

/// `NewlineAtEndOfFile`'s `lineSeparator`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineSeparator {
    Crlf,
    Cr,
    Lf,
    LfCrCrlf,
}

#[derive(Debug)]
pub enum FileSetModule {
    TreeWalker {
        file_extensions: Vec<String>,
        checks: Vec<CheckModule>,
    },
    NewlineAtEndOfFile {
        common: Common,
        file_extensions: Vec<String>,
        line_separator: LineSeparator,
    },
}

/// The `Checker` and what it runs.
#[derive(Debug)]
pub struct Config {
    pub file_extensions: Vec<String>,
    pub modules: Vec<FileSetModule>,
    /// A `SuppressWarningsFilter` is configured: messages inside what a
    /// `@SuppressWarnings` naming their check annotates are dropped.
    pub suppress_warnings_filter: bool,
}

/// An element of the configuration file.
#[derive(Debug, Default)]
struct Element {
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<Self>,
}

impl Element {
    fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Attribute value normalisation (line ends and tabs become spaces) and
/// the predefined and character references.
fn attribute_value(raw: &str) -> Result<String> {
    let mut out = String::new();
    let mut rest = raw;
    while let Some(i) = rest.find(['&', '\t', '\n', '\r']) {
        out.push_str(&rest[..i]);
        let c = rest.as_bytes()[i];
        if c != b'&' {
            out.push(' ');
            rest = &rest[i + 1..];
            continue;
        }
        let end = rest[i..]
            .find(';')
            .ok_or_else(|| anyhow!("unterminated reference in {raw:?}"))?;
        let name = &rest[i + 1..i + end];
        let expanded = match name {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let code = name.strip_prefix("#x").map_or_else(
                    || name.strip_prefix('#').and_then(|dec| dec.parse().ok()),
                    |hex| u32::from_str_radix(hex, 16).ok(),
                );
                code.and_then(char::from_u32)
                    .ok_or_else(|| anyhow!("unknown reference &{name}; in {raw:?}"))?
            }
        };
        out.push(expanded);
        rest = &rest[i + end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn parse_xml(text: &str) -> Result<Element> {
    let mut stack: Vec<Element> = vec![Element::default()];
    let mut pending: Option<Element> = None;
    for token in Tokenizer::from(text) {
        match token.map_err(|e| anyhow!("{e}"))? {
            Token::ElementStart { local, .. } => {
                pending = Some(Element {
                    name: local.as_str().to_string(),
                    ..Element::default()
                });
            }
            Token::Attribute { local, value, .. } => {
                if let Some(p) = pending.as_mut() {
                    p.attributes
                        .push((local.as_str().to_string(), attribute_value(value.as_str())?));
                }
            }
            Token::ElementEnd { end, .. } => match end {
                ElementEnd::Open => {
                    if let Some(p) = pending.take() {
                        stack.push(p);
                    }
                }
                ElementEnd::Empty => {
                    if let (Some(p), Some(parent)) = (pending.take(), stack.last_mut()) {
                        parent.children.push(p);
                    }
                }
                ElementEnd::Close(_, local) => {
                    let element = stack
                        .pop()
                        .ok_or_else(|| anyhow!("unbalanced </{}>", local.as_str()))?;
                    if element.name != local.as_str() {
                        bail!("</{}> closes <{}>", local.as_str(), element.name);
                    }
                    stack
                        .last_mut()
                        .ok_or_else(|| anyhow!("unbalanced </{}>", local.as_str()))?
                        .children
                        .push(element);
                }
            },
            _ => {}
        }
    }
    let mut document = stack.pop().ok_or_else(|| anyhow!("no document"))?;
    if !stack.is_empty() {
        bail!("unclosed <{}>", document.name);
    }
    let root = document
        .children
        .pop()
        .ok_or_else(|| anyhow!("no <module> element"))?;
    Ok(root)
}

/// A module's `<property>` values (with `${...}` resolved the only way the
/// command line can without system properties: through `default`) and its
/// `<message>` overrides.
struct Properties {
    values: Vec<(String, String)>,
    messages: HashMap<String, String>,
    children: Vec<Element>,
}

fn resolve_property(name: &str, value: &str, default: Option<&str>) -> Result<String> {
    let mut out = String::new();
    let mut rest = value;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        if let Some(stripped) = after.strip_prefix('$') {
            out.push('$');
            rest = stripped;
        } else if let Some(inner) = after.strip_prefix('{') {
            let end = inner
                .find('}')
                .ok_or_else(|| anyhow!("Syntax error in property: {value}"))?;
            match default {
                Some(d) => return Ok(d.to_string()),
                None => bail!(
                    "Property ${{{}}} has not been set (property {name:?})",
                    &inner[..end]
                ),
            }
        } else {
            out.push('$');
            rest = after;
        }
    }
    out.push_str(rest);
    Ok(out)
}

fn split_module(element: Element) -> Result<Properties> {
    let mut values = Vec::new();
    let mut messages = HashMap::new();
    let mut children = Vec::new();
    for child in element.children {
        match child.name.as_str() {
            "property" => {
                let name = child
                    .attribute("name")
                    .ok_or_else(|| anyhow!("<property> without a name"))?;
                let value = child
                    .attribute("value")
                    .ok_or_else(|| anyhow!("<property name={name:?}> without a value"))?;
                let value = resolve_property(name, value, child.attribute("default"))?;
                values.push((name.to_string(), value));
            }
            "message" => {
                let key = child
                    .attribute("key")
                    .ok_or_else(|| anyhow!("<message> without a key"))?;
                let value = child
                    .attribute("value")
                    .ok_or_else(|| anyhow!("<message key={key:?}> without a value"))?;
                validate_pattern(value).map_err(|e| anyhow!("message {key:?}: {e}"))?;
                messages.insert(key.to_string(), value.to_string());
            }
            "module" => children.push(child),
            "metadata" => {}
            other => bail!("unexpected element <{other}>"),
        }
    }
    Ok(Properties {
        values,
        messages,
        children,
    })
}

/// commons-beanutils' `BooleanConverter`.
fn parse_bool(module: &str, name: &str, value: &str) -> Result<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "y" | "on" | "1" => Ok(true),
        "false" | "no" | "n" | "off" | "0" => Ok(false),
        _ => bail!("cannot initialize module {module} - Cannot set property '{name}' to '{value}'"),
    }
}

fn parse_int(module: &str, name: &str, value: &str) -> Result<i32> {
    value.trim().parse().map_err(|_| {
        anyhow!("cannot initialize module {module} - Cannot set property '{name}' to '{value}'")
    })
}

/// `RelaxedStringArrayConverter`, with `setFileExtensions`' leading dot.
fn parse_extensions(value: &str) -> Vec<String> {
    value
        .trim()
        .split(',')
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(|e| {
            if e.starts_with('.') {
                e.to_string()
            } else {
                format!(".{e}")
            }
        })
        .collect()
}

fn parse_severity(module: &str, value: &str) -> Result<Severity> {
    Severity::parse(value).ok_or_else(|| {
        anyhow!("cannot initialize module {module} - Cannot set property 'severity' to '{value}'")
    })
}

/// The module class a name refers to: `Name`, `NameCheck`, or the fully
/// qualified class.
fn resolve_name<'a>(name: &str, known: &[(&'a str, &str)]) -> Option<&'a str> {
    known.iter().find_map(|&(short, package)| {
        let full = format!("com.puppycrawl.tools.checkstyle.{package}.{short}");
        let matches = name == short
            || name == format!("{short}Check")
            || name == full
            || name == format!("{full}Check");
        matches.then_some(short)
    })
}

/// The `tokens` property, removed from the list once it is checked.
fn check_tokens(name: &str, kind: &CheckKind, props: &mut Vec<(String, String)>) -> Result<()> {
    // These take more tokens than their defaults, and none is required:
    // `tokens` would change what they look at, which is not reproduced.
    if matches!(
        kind,
        CheckKind::EmptyBlock { .. }
            | CheckKind::UnnecessarySemicolonAfterTypeMemberDeclaration
            | CheckKind::UnnecessaryParentheses
            | CheckKind::UnnecessarySemicolonAfterOuterTypeDeclaration
            | CheckKind::Name {
                check: NameCheck::Type(_) | NameCheck::LocalFinalVariable,
                ..
            }
    ) && props.iter().any(|(n, _)| n == "tokens")
    {
        bail!("icheckstyle does not implement property 'tokens' of module {name}");
    }
    // `tokens`: these checks accept exactly their default tokens, so the
    // property can only restate them.
    if let Some(i) = props.iter().position(|(n, _)| n == "tokens") {
        let (_, value) = props.remove(i);
        let accepted = super::checks::tokens(kind);
        for token in value.split(',').map(str::trim).filter(|t| !t.is_empty()) {
            let ty = super::tables::TOKEN_NAMES.iter().position(|n| *n == token);
            let known = ty.is_some_and(|t| u16::try_from(t).is_ok_and(|t| accepted.contains(&t)))
                || token_type_name_matches(token, accepted);
            if !known {
                bail!(
                    "cannot initialize module {name} - Token \"{token}\" was not found in Acceptable tokens list in check {name}"
                );
            }
        }
    }
    Ok(())
}

/// A bool property, removed from the list; `default` when it is not set.
fn take_bool(
    props: &mut Vec<(String, String)>,
    module: &str,
    prop: &str,
    default: bool,
) -> Result<bool> {
    take(props, prop).map_or(Ok(default), |value| parse_bool(module, prop, &value))
}

/// The checks added with rsconstruct 0.9.215.
fn added_check_kind(name: &str, props: &mut Vec<(String, String)>) -> Result<CheckKind> {
    Ok(match name {
        "InnerAssignment" => CheckKind::InnerAssignment,
        "MissingSwitchDefault" => CheckKind::MissingSwitchDefault,
        "MultipleVariableDeclarations" => CheckKind::MultipleVariableDeclarations,
        "MutableException" => {
            const DEFAULT: &str = "^.*Exception$|^.*Error$|^.*Throwable$";
            let mut pattern = |prop: &str| -> Result<String> {
                let value = props
                    .iter()
                    .position(|(n, _)| n == prop)
                    .map_or_else(|| DEFAULT.to_string(), |i| props.remove(i).1);
                Regex::new(&value).map_err(|e| {
                    anyhow!("cannot initialize module MutableException - {prop} {value:?}: {e}")
                })?;
                Ok(value)
            };
            let format = pattern("format")?;
            let extended = pattern("extendedClassNameFormat")?;
            CheckKind::MutableException {
                format: Regex::new(&format)?,
                // `Matcher.matches`: the whole name.
                extended_class_name_format: Regex::new(&format!("^(?:{extended})$"))?,
            }
        }
        "NoClone" => CheckKind::NoClone,
        "NoFinalizer" => CheckKind::NoFinalizer,
        "OneTopLevelClass" => CheckKind::OneTopLevelClass,
        "OuterTypeFilename" => CheckKind::OuterTypeFilename,
        "EmptyBlock" => {
            let option = take(props, "option").unwrap_or_else(|| "statement".to_string());
            let statement = match option.trim().to_uppercase().as_str() {
                "STATEMENT" => true,
                "TEXT" => false,
                _ => bail!(
                    "cannot initialize module EmptyBlock - Cannot set property 'option' to '{option}'"
                ),
            };
            CheckKind::EmptyBlock { statement }
        }
        "EmptyCatchBlock" => {
            let mut pattern = |prop: &str, default: &str| -> Result<Regex> {
                let value = take(props, prop).unwrap_or_else(|| default.to_string());
                Regex::new(&value).map_err(|e| {
                    anyhow!("cannot initialize module EmptyCatchBlock - {prop} {value:?}: {e}")
                })
            };
            CheckKind::EmptyCatchBlock {
                exception_variable_name: pattern("exceptionVariableName", "^$")?,
                comment_format: pattern("commentFormat", ".*")?,
            }
        }
        "FinalClass" => CheckKind::FinalClass,
        "IllegalThrows" => {
            let ignore_overridden_methods =
                take_bool(props, name, "ignoreOverriddenMethods", true)?;
            // `CheckUtil.parseClassNames`: a qualified name brings its
            // short name along.
            let illegal_class_names = take(props, "illegalClassNames").map_or_else(
                || {
                    [
                        "Error",
                        "RuntimeException",
                        "Throwable",
                        "java.lang.Error",
                        "java.lang.RuntimeException",
                        "java.lang.Throwable",
                    ]
                    .iter()
                    .map(ToString::to_string)
                    .collect()
                },
                |value| parse_class_names(&value),
            );
            let ignored_method_names = take(props, "ignoredMethodNames").map_or_else(
                || HashSet::from(["finalize".to_string()]),
                |value| string_array(&value).into_iter().collect(),
            );
            CheckKind::IllegalThrows {
                illegal_class_names,
                ignored_method_names,
                ignore_overridden_methods,
            }
        }
        "ModifierOrder" => CheckKind::ModifierOrder,
        "UnnecessarySemicolonAfterTypeMemberDeclaration" => {
            CheckKind::UnnecessarySemicolonAfterTypeMemberDeclaration
        }
        _ => round2_check_kind(name, props)?,
    })
}

/// `CheckUtil.parseClassNames`: a qualified name brings its short name
/// along.
fn parse_class_names(value: &str) -> HashSet<String> {
    let mut names = HashSet::new();
    for name in string_array(value) {
        if let Some(dot) = name.rfind('.')
            && dot < name.len() - 1
        {
            names.insert(name[dot + 1..].to_string());
        }
        names.insert(name);
    }
    names
}

/// The checks added with rsconstruct 0.9.216.
fn round2_check_kind(name: &str, props: &mut Vec<(String, String)>) -> Result<CheckKind> {
    Ok(match name {
        "IllegalCatch" => CheckKind::IllegalCatch {
            illegal_class_names: take(props, "illegalClassNames").map_or_else(
                || {
                    [
                        "Exception",
                        "Error",
                        "RuntimeException",
                        "Throwable",
                        "java.lang.Error",
                        "java.lang.Exception",
                        "java.lang.RuntimeException",
                        "java.lang.Throwable",
                    ]
                    .iter()
                    .map(ToString::to_string)
                    .collect()
                },
                |value| parse_class_names(&value),
            ),
        },
        "DeclarationOrder" => CheckKind::DeclarationOrder {
            ignore_constructors: take_bool(props, name, "ignoreConstructors", false)?,
            ignore_modifiers: take_bool(props, name, "ignoreModifiers", false)?,
        },
        "UnnecessaryParentheses" => CheckKind::UnnecessaryParentheses,
        "SuppressWarningsHolder" => {
            // Aliases change which check a name means; not reproduced.
            if take(props, "aliasList").is_some_and(|v| !v.trim().is_empty()) {
                bail!("icheckstyle does not implement property 'aliasList' of module {name}");
            }
            CheckKind::SuppressWarningsHolder
        }
        _ => round3_check_kind(name, props)?,
    })
}

/// A `Pattern` property, removed from the list: the compiled pattern and
/// its text.
fn take_pattern(
    props: &mut Vec<(String, String)>,
    module: &str,
    prop: &str,
    default: &str,
) -> Result<(Regex, String)> {
    let value = take(props, prop).unwrap_or_else(|| default.to_string());
    let regex = Regex::new(&value)
        .map_err(|e| anyhow!("cannot initialize module {module} - {prop} {value:?}: {e}"))?;
    Ok((regex, value))
}

/// An int property, removed from the list.
fn take_int(
    props: &mut Vec<(String, String)>,
    module: &str,
    prop: &str,
    default: i32,
) -> Result<i32> {
    take(props, prop).map_or(Ok(default), |value| parse_int(module, prop, &value))
}

/// `AbstractAccessControlNameCheck`'s `applyToPublic`, ... properties.
fn take_apply_to(props: &mut Vec<(String, String)>, module: &str) -> Result<Access> {
    let mut access = 0;
    for (prop, level) in [
        ("applyToPublic", Access::PUBLIC),
        ("applyToProtected", Access::PROTECTED),
        ("applyToPackage", Access::PACKAGE),
        ("applyToPrivate", Access::PRIVATE),
    ] {
        if take_bool(props, module, prop, true)? {
            access |= level;
        }
    }
    Ok(Access(access))
}

/// `ParameterNameCheck.accessModifiers`, through
/// `RelaxedAccessModifierArrayConverter`: comma-separated, trimmed,
/// each `AccessModifierOption.getInstance`.
fn take_access_modifiers(props: &mut Vec<(String, String)>, module: &str) -> Result<Access> {
    let Some(value) = take(props, "accessModifiers") else {
        return Ok(Access::ALL);
    };
    let mut access = 0;
    for token in value.trim().split(',').filter(|t| !t.is_empty()) {
        access |= match token.trim().to_uppercase().as_str() {
            "PUBLIC" => Access::PUBLIC,
            "PROTECTED" => Access::PROTECTED,
            "PACKAGE" => Access::PACKAGE,
            "PRIVATE" => Access::PRIVATE,
            _ => bail!(
                "cannot initialize module {module} - Cannot set property 'accessModifiers' to '{value}'"
            ),
        };
    }
    Ok(Access(access))
}

/// The checks added with rsconstruct 0.9.217.
fn round3_check_kind(name: &str, props: &mut Vec<(String, String)>) -> Result<CheckKind> {
    const LOWER_CAMEL: &str = "^[a-z][a-zA-Z0-9]*$";
    const ONE_CAPITAL: &str = "^[A-Z]$";
    let (check, default) = match name {
        "CatchParameterName" => (NameCheck::CatchParameter, "^(e|t|ex|[a-z][a-z][a-zA-Z]+)$"),
        "ClassTypeParameterName" => (NameCheck::ClassTypeParameter, ONE_CAPITAL),
        "ConstantName" => (
            NameCheck::Constant(take_apply_to(props, name)?),
            "^[A-Z][A-Z0-9]*(_[A-Z0-9]+)*$",
        ),
        "InterfaceTypeParameterName" => (NameCheck::InterfaceTypeParameter, ONE_CAPITAL),
        "LambdaParameterName" => (NameCheck::LambdaParameter, LOWER_CAMEL),
        "LocalFinalVariableName" => (NameCheck::LocalFinalVariable, LOWER_CAMEL),
        "LocalVariableName" => (
            NameCheck::LocalVariable {
                allow_one_char_var_in_for_loop: take_bool(
                    props,
                    name,
                    "allowOneCharVarInForLoop",
                    false,
                )?,
            },
            LOWER_CAMEL,
        ),
        "MemberName" => (NameCheck::Member(take_apply_to(props, name)?), LOWER_CAMEL),
        "MethodName" => (
            NameCheck::Method {
                access: take_apply_to(props, name)?,
                allow_class_name: take_bool(props, name, "allowClassName", false)?,
            },
            LOWER_CAMEL,
        ),
        "MethodTypeParameterName" => (NameCheck::MethodTypeParameter, ONE_CAPITAL),
        "ParameterName" => (
            NameCheck::Parameter {
                ignore_overridden: take_bool(props, name, "ignoreOverridden", false)?,
                access_modifiers: take_access_modifiers(props, name)?,
            },
            LOWER_CAMEL,
        ),
        "PatternVariableName" => (NameCheck::PatternVariable, LOWER_CAMEL),
        "RecordTypeParameterName" => (NameCheck::RecordTypeParameter, ONE_CAPITAL),
        "StaticVariableName" => (
            NameCheck::StaticVariable(take_apply_to(props, name)?),
            LOWER_CAMEL,
        ),
        "TypeName" => (
            NameCheck::Type(take_apply_to(props, name)?),
            "^[A-Z][a-zA-Z0-9]*$",
        ),
        _ => return round3_other_kind(name, props),
    };
    let (format, pattern) = take_pattern(props, name, "format", default)?;
    Ok(CheckKind::Name {
        check,
        format,
        pattern,
    })
}

fn round3_other_kind(name: &str, props: &mut Vec<(String, String)>) -> Result<CheckKind> {
    Ok(match name {
        "PackageName" => {
            let (format, pattern) = take_pattern(
                props,
                name,
                "format",
                "^[a-z]+(\\.[a-zA-Z_][a-zA-Z0-9_]*)*$",
            )?;
            CheckKind::PackageName { format, pattern }
        }
        "SuperClone" => CheckKind::SuperClone,
        "SuperFinalize" => CheckKind::SuperFinalize,
        "AvoidNestedBlocks" => CheckKind::AvoidNestedBlocks {
            allow_in_switch_case: take_bool(props, name, "allowInSwitchCase", false)?,
        },
        "UnnecessarySemicolonInEnumeration" => CheckKind::UnnecessarySemicolonInEnumeration,
        "UnnecessarySemicolonInTryWithResources" => {
            CheckKind::UnnecessarySemicolonInTryWithResources {
                allow_when_no_brace_after_semicolon: take_bool(
                    props,
                    name,
                    "allowWhenNoBraceAfterSemicolon",
                    true,
                )?,
            }
        }
        "UnnecessarySemicolonAfterOuterTypeDeclaration" => {
            CheckKind::UnnecessarySemicolonAfterOuterTypeDeclaration
        }
        "InterfaceIsType" => CheckKind::InterfaceIsType {
            allow_marker_interfaces: take_bool(props, name, "allowMarkerInterfaces", true)?,
        },
        "NestedForDepth" => CheckKind::NestedForDepth {
            max: take_int(props, name, "max", 1)?,
        },
        "NestedIfDepth" => CheckKind::NestedIfDepth {
            max: take_int(props, name, "max", 1)?,
        },
        "NestedTryDepth" => CheckKind::NestedTryDepth {
            max: take_int(props, name, "max", 1)?,
        },
        "AvoidDoubleBraceInitialization" => CheckKind::AvoidDoubleBraceInitialization,
        other => bail!("icheckstyle does not implement module '{other}'"),
    })
}

/// Remove a property and give its value.
fn take(props: &mut Vec<(String, String)>, name: &str) -> Option<String> {
    let index = props.iter().position(|(n, _)| n == name)?;
    Some(props.remove(index).1)
}

/// A `String[]` property: split at commas, trimmed, empty items dropped.
fn string_array(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(ToString::to_string)
        .collect()
}

fn unknown_property(module: &str, name: &str) -> anyhow::Error {
    anyhow!(
        "cannot initialize module {module} - Property '{name}' does not exist, please check the documentation"
    )
}

/// `severity`, `id` and `tabWidth`, inherited unless set.
fn common(
    module: &str,
    props: &mut Vec<(String, String)>,
    inherited: &Common,
    messages: HashMap<String, String>,
) -> Result<Common> {
    let mut common = Common {
        severity: inherited.severity,
        id: None,
        tab_width: inherited.tab_width,
        messages,
    };
    // Checkstyle's `setTabWidth` takes any int and `lengthExpandedTabs`
    // divides by it: a width of 0 is an `ArithmeticException` on the first
    // tab, a negative one produces nonsense columns. Neither is a
    // configuration anyone means, so both are refused here.
    let mut non_positive_tab_width = None;
    props.retain(|(name, value)| match name.as_str() {
        "severity" => {
            common.severity = match parse_severity(module, value) {
                Ok(s) => s,
                Err(_) => return true,
            };
            false
        }
        "id" => {
            common.id = Some(value.clone());
            false
        }
        "tabWidth" => match parse_int(module, name, value) {
            Ok(w) if w > 0 => {
                common.tab_width = w;
                false
            }
            Ok(_) => {
                non_positive_tab_width = Some(value.clone());
                true
            }
            Err(_) => true,
        },
        _ => true,
    });
    if let Some(value) = non_positive_tab_width {
        bail!(
            "cannot initialize module {module} - Cannot set property 'tabWidth' to '{value}': the tab width must be a positive number"
        );
    }
    if let Some((name, value)) = props
        .iter()
        .find(|(n, _)| n == "severity" || n == "tabWidth")
    {
        bail!("cannot initialize module {module} - Cannot set property '{name}' to '{value}'");
    }
    Ok(common)
}

fn check_module(element: Element, inherited: &Common) -> Result<CheckModule> {
    let raw_name = element.attribute("name").unwrap_or_default().to_string();
    let name = resolve_name(&raw_name, CHECKS).ok_or_else(|| {
        anyhow!(
            "icheckstyle does not implement module '{raw_name}' (under TreeWalker it implements: {})",
            CHECKS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ")
        )
    })?;
    let Properties {
        values: mut props,
        messages,
        children,
    } = split_module(element)?;
    if let Some(child) = children.first() {
        bail!(
            "cannot initialize module {name} - {} is not allowed as a child in {name}",
            child.attribute("name").unwrap_or_default()
        );
    }
    let common = common(name, &mut props, inherited, messages)?;
    let kind = match name {
        "ArrayTypeStyle" => CheckKind::ArrayTypeStyle {
            java_style: take_bool(&mut props, name, "javaStyle", true)?,
        },
        "CovariantEquals" => CheckKind::CovariantEquals,
        "DefaultComesLast" => CheckKind::DefaultComesLast {
            skip_if_last_and_shared_with_case: take_bool(
                &mut props,
                name,
                "skipIfLastAndSharedWithCase",
                false,
            )?,
        },
        "EmptyStatement" => CheckKind::EmptyStatement,
        "EqualsHashCode" => CheckKind::EqualsHashCode,
        "FallThrough" => {
            let check_last_case_group = take_bool(&mut props, name, "checkLastCaseGroup", false)?;
            let pattern = props
                .iter()
                .position(|(n, _)| n == "reliefPattern")
                .map_or_else(
                    || "falls?[ -]?thr(u|ough)".to_string(),
                    |i| props.remove(i).1,
                );
            let relief_pattern = Regex::new(&pattern).map_err(|e| {
                anyhow!("cannot initialize module FallThrough - reliefPattern {pattern:?}: {e}")
            })?;
            CheckKind::FallThrough {
                check_last_case_group,
                relief_pattern,
            }
        }
        "ModifiedControlVariable" => CheckKind::ModifiedControlVariable {
            skip_enhanced_for_loop_variable: take_bool(
                &mut props,
                name,
                "skipEnhancedForLoopVariable",
                false,
            )?,
        },
        "OneStatementPerLine" => CheckKind::OneStatementPerLine {
            treat_try_resources_as_statement: take_bool(
                &mut props,
                name,
                "treatTryResourcesAsStatement",
                false,
            )?,
        },
        "RedundantImport" => CheckKind::RedundantImport,
        "SimplifyBooleanExpression" => CheckKind::SimplifyBooleanExpression,
        "SimplifyBooleanReturn" => CheckKind::SimplifyBooleanReturn,
        "StringLiteralEquality" => CheckKind::StringLiteralEquality,
        "UnusedImports" => CheckKind::UnusedImports {
            process_javadoc: take_bool(&mut props, name, "processJavadoc", true)?,
        },
        "UpperEll" => CheckKind::UpperEll,
        _ => added_check_kind(name, &mut props)?,
    };
    check_tokens(name, &kind, &mut props)?;
    if let Some((prop, _)) = props.first() {
        return Err(unknown_property(name, prop));
    }
    Ok(CheckModule { common, kind })
}

/// `TokenTypes` names that differ from the grammar's (`LITERAL_TRUE` for
/// `"true"`, ...).
fn token_type_name_matches(token: &str, accepted: &[u16]) -> bool {
    accepted.iter().any(|&ty| {
        let grammar = super::tables::TOKEN_NAMES
            .get(usize::from(ty))
            .copied()
            .unwrap_or("");
        let literal = grammar.trim_matches('"');
        grammar.starts_with('"') && token == format!("LITERAL_{}", literal.to_ascii_uppercase())
    })
}

fn tree_walker(element: Element, inherited: &Common) -> Result<FileSetModule> {
    let Properties {
        values: mut props,
        messages,
        children,
    } = split_module(element)?;
    let common = common("TreeWalker", &mut props, inherited, messages)?;
    let mut file_extensions = vec![".java".to_string()];
    for (name, value) in props {
        match name.as_str() {
            "fileExtensions" => file_extensions = parse_extensions(&value),
            _ => return Err(unknown_property("TreeWalker", &name)),
        }
    }
    let child_context = Common {
        severity: common.severity,
        id: None,
        tab_width: common.tab_width,
        messages: HashMap::new(),
    };
    let checks = children
        .into_iter()
        .map(|c| check_module(c, &child_context))
        .collect::<Result<Vec<_>>>()?;
    Ok(FileSetModule::TreeWalker {
        file_extensions,
        checks,
    })
}

fn newline_at_end_of_file(element: Element, inherited: &Common) -> Result<FileSetModule> {
    let Properties {
        values: mut props,
        messages,
        children,
    } = split_module(element)?;
    if !children.is_empty() {
        bail!("cannot initialize module NewlineAtEndOfFile - it has no child modules");
    }
    let common = common("NewlineAtEndOfFile", &mut props, inherited, messages)?;
    let mut file_extensions = Vec::new();
    let mut line_separator = LineSeparator::LfCrCrlf;
    for (name, value) in props {
        match name.as_str() {
            "fileExtensions" => file_extensions = parse_extensions(&value),
            "lineSeparator" => {
                line_separator = match value.trim().to_ascii_uppercase().as_str() {
                    "CRLF" => LineSeparator::Crlf,
                    "CR" => LineSeparator::Cr,
                    "LF" | "SYSTEM" => LineSeparator::Lf,
                    "LF_CR_CRLF" => LineSeparator::LfCrCrlf,
                    _ => bail!(
                        "cannot initialize module NewlineAtEndOfFile - Cannot set property 'lineSeparator' to '{value}'"
                    ),
                }
            }
            _ => return Err(unknown_property("NewlineAtEndOfFile", &name)),
        }
    }
    Ok(FileSetModule::NewlineAtEndOfFile {
        common,
        file_extensions,
        line_separator,
    })
}

const FILE_SET_MODULES: &[(&str, &str)] = &[
    ("TreeWalker", ""),
    ("NewlineAtEndOfFile", "checks"),
    ("SuppressWarningsFilter", "filters"),
];

/// Read a configuration file's text.
pub fn parse(text: &str) -> Result<Config> {
    let root = parse_xml(text)?;
    let root_name = root.attribute("name").unwrap_or_default().to_string();
    if root.name != "module"
        || !(root_name == "Checker" || root_name == "com.puppycrawl.tools.checkstyle.Checker")
    {
        bail!("the configuration's root must be <module name=\"Checker\">, not {root_name:?}");
    }
    let Properties {
        values: mut props,
        messages,
        children,
    } = split_module(root)?;
    if !messages.is_empty() {
        bail!("Checker has no messages to override");
    }
    let base = Common {
        severity: Severity::Error,
        id: None,
        tab_width: 8,
        messages: HashMap::new(),
    };
    let checker = common("Checker", &mut props, &base, HashMap::new())?;
    if checker.id.is_some() {
        return Err(unknown_property("Checker", "id"));
    }
    let mut file_extensions = Vec::new();
    for (name, value) in props {
        match name.as_str() {
            "fileExtensions" => file_extensions = parse_extensions(&value),
            "charset" => {
                if !value.trim().eq_ignore_ascii_case("utf-8")
                    && !value.trim().eq_ignore_ascii_case("utf8")
                {
                    bail!("icheckstyle reads UTF-8 only (charset {value:?})");
                }
            }
            "haltOnException" => {
                if !parse_bool("Checker", &name, &value)? {
                    bail!("icheckstyle does not implement haltOnException = false");
                }
            }
            "localeLanguage" => {
                if !value.is_empty() && value != "en" {
                    bail!("icheckstyle has English messages only (localeLanguage {value:?})");
                }
            }
            "localeCountry" | "cacheFile" | "basedir" => {}
            _ => return Err(unknown_property("Checker", &name)),
        }
    }
    let mut modules = Vec::new();
    let mut suppress_warnings_filter = false;
    for child in children {
        let raw = child.attribute("name").unwrap_or_default().to_string();
        let name = resolve_name(&raw, FILE_SET_MODULES).or_else(|| {
            (raw == "com.puppycrawl.tools.checkstyle.TreeWalker").then_some("TreeWalker")
        });
        modules.push(match name {
            Some("TreeWalker") => tree_walker(child, &checker)?,
            Some("SuppressWarningsFilter") => {
                let Properties {
                    values, children, ..
                } = split_module(child)?;
                if let Some((prop, _)) = values.first() {
                    return Err(unknown_property("SuppressWarningsFilter", prop));
                }
                if !children.is_empty() {
                    bail!("cannot initialize module SuppressWarningsFilter - it has no child modules");
                }
                suppress_warnings_filter = true;
                continue;
            }
            Some(_) => newline_at_end_of_file(child, &checker)?,
            None if resolve_name(&raw, CHECKS).is_some() => {
                bail!("cannot initialize module {raw} - it must be a child of TreeWalker, not of Checker")
            }
            None => bail!(
                "icheckstyle does not implement module '{raw}' (under Checker it implements: TreeWalker, NewlineAtEndOfFile, SuppressWarningsFilter)"
            ),
        });
    }
    Ok(Config {
        file_extensions,
        modules,
        suppress_warnings_filter,
    })
}
