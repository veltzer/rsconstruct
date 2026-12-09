//! The ported policies of severity 3, each from its module in
//! `Perl::Critic` 1.156.

use std::collections::HashSet;

use super::document::CriticDoc;
use super::policies::{Explanation, Found, Policy, Settings, found, our_variables, sub_prototype};
use super::ppi::version::Version;
use super::ppi::{Class, DOCUMENT, Doc, Id};
use super::utils::{
    Arg, Fatal, Node, first_arg, is_function_call, is_hash_key, is_included_module_name,
    is_method_call, is_subroutine_name, parse_arg_list, precedence_of,
};

/// `violates` for the policies of severity 3.
pub fn violates(
    policy: Policy,
    settings: &Settings,
    critic: &CriticDoc,
    elem: Id,
) -> Result<Vec<Found>, Fatal> {
    Ok(match policy {
        Policy::ProhibitImplicitNewlines => prohibit_implicit_newlines(critic, elem),
        Policy::ProhibitFormats => prohibit_formats(critic, elem),
        Policy::ProhibitUniversalCan => prohibit_universal(critic, elem, "can"),
        Policy::ProhibitUniversalIsa => prohibit_universal(critic, elem, "isa"),
        Policy::ProhibitVoidGrep => prohibit_void(critic, elem, "grep")?,
        Policy::ProhibitVoidMap => prohibit_void(critic, elem, "map")?,
        Policy::ProhibitAutoloading => prohibit_autoloading(critic, elem),
        Policy::ProhibitExplicitIsa => prohibit_explicit_isa(critic, elem),
        Policy::ProtectPrivateVars => protect_private_vars(critic, elem),
        Policy::RequireQuotedHeredocTerminator => require_quoted_heredoc_terminator(critic, elem),
        Policy::ProhibitJoinedReadline => prohibit_joined_readline(critic, elem)?,
        Policy::ProhibitUnrestrictedNoCritic => prohibit_unrestricted_no_critic(critic),
        Policy::ProhibitSpecialLiteralHeredocTerminator => {
            prohibit_special_literal_heredoc_terminator(critic, elem)
        }
        Policy::RequireInitializationForLocalVars => {
            require_initialization_for_local_vars(critic, elem)
        }
        Policy::ProhibitVersionStrings => prohibit_version_strings(critic, elem),
        Policy::RequireCheckedOpen => require_checked_open(settings, critic, elem)?,
        Policy::RequireSimpleSortBlock => require_simple_sort_block(critic, elem),
        Policy::ProhibitBacktickOperators => prohibit_backtick_operators(settings, critic, elem)?,
        Policy::ProhibitLvalueSubstr => prohibit_lvalue_substr(critic, elem),
        Policy::ProhibitShiftRef => prohibit_shift_ref(critic, elem),
        Policy::ProhibitExcessMainComplexity => prohibit_excess_main_complexity(settings, critic),
        Policy::ProhibitExcessComplexity => prohibit_excess_complexity(settings, critic, elem),
        Policy::ProhibitCascadingIfElse => prohibit_cascading_if_else(settings, critic, elem)?,
        Policy::ProhibitDeepNests => prohibit_deep_nests(settings, critic, elem),
        Policy::ProhibitComplexMappings => prohibit_complex_mappings(settings, critic, elem),
        Policy::ProhibitHardTabs => prohibit_hard_tabs(settings, critic, elem),
        Policy::ProhibitReusedNames => prohibit_reused_names(settings, critic, elem),
        Policy::RequireTestLabels => require_test_labels(settings, critic, elem),
        Policy::ProhibitConditionalUseStatements => {
            prohibit_conditional_use_statements(critic, elem)?
        }
        Policy::ProhibitAmbiguousNames => prohibit_ambiguous_names(settings, critic, elem),
        Policy::ProhibitPackageVars => prohibit_package_vars(settings, critic, elem),
        Policy::ProhibitNegativeExpressionsInUnlessAndUntilConditions => {
            prohibit_negative_expressions(critic, elem)
        }
        Policy::ProhibitManyArgs => prohibit_many_args(settings, critic, elem)?,
        Policy::ProhibitMismatchedOperators => prohibit_mismatched_operators(critic, elem)?,
        Policy::ProhibitComplexVersion => prohibit_complex_version(settings, critic, elem),
        Policy::ProtectPrivateSubs => protect_private_subs(settings, critic, elem),
        Policy::ProhibitQuotesAsQuotelikeOperatorDelimiters => {
            prohibit_quotes_as_quotelike_operator_delimiters(settings, critic, elem)
        }
        Policy::RequireCarping => require_carping(settings, critic, elem),
        Policy::ProhibitCaptureWithoutTest => prohibit_capture_without_test(settings, critic, elem),
        Policy::RequireCheckingReturnValueOfEval => {
            require_checking_return_value_of_eval(critic, elem)?
        }
        _ => unreachable!("{} is not a policy of severity 3", policy.short_name()),
    })
}

/// `is_in_void_context`.
fn is_in_void_context(doc: &Doc, token: Id) -> Result<bool, Fatal> {
    if doc.sprevious_sibling(token).is_some() {
        return Ok(false);
    }
    let statement = doc
        .statement(token)
        .ok_or_else(|| "Can't call method \"parent\" on an undefined value".to_string())?;
    if let Some(parent) = doc.parent(statement) {
        if [
            Class::StructureList,
            Class::StructureFor,
            Class::StructureCondition,
            Class::StructureConstructor,
            Class::StructureSubscript,
        ]
        .into_iter()
        .any(|c| doc.isa(parent, c))
        {
            return Ok(false);
        }
        let in_block = doc.isa(parent, Class::StructureBlock);
        if in_block && doc.snext_sibling(statement).is_some() {
            return Ok(true);
        }
        if let Some(grandparent) = doc.parent(parent)
            && in_block
            && !doc.isa(grandparent, Class::StatementCompound)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// A word naming a function `name`, called.
fn is_call_of(doc: &Doc, elem: Id, names: &[&[u8]]) -> bool {
    names.contains(&doc.text(elem)) && is_function_call(doc, elem)
}

/// `ProhibitImplicitNewlines`.
fn prohibit_implicit_newlines(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    if !critic.doc.quote_string(elem).contains(&b'\n') {
        return Vec::new();
    }
    found("Literal line breaks in a string", elem)
}

/// `ProhibitFormats`.
fn prohibit_formats(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    if !is_call_of(&critic.doc, elem, &[b"format"]) {
        return Vec::new();
    }
    found("Format used", elem)
}

/// `ProhibitUniversalCan` and `ProhibitUniversalIsa`.
fn prohibit_universal(critic: &CriticDoc, elem: Id, method: &str) -> Vec<Found> {
    let qualified = format!("UNIVERSAL::{method}");
    if !is_call_of(
        &critic.doc,
        elem,
        &[method.as_bytes(), qualified.as_bytes()],
    ) {
        return Vec::new();
    }
    found(
        format!("UNIVERSAL::{method} should not be used as a function"),
        elem,
    )
}

/// `ProhibitVoidGrep` and `ProhibitVoidMap`.
fn prohibit_void(critic: &CriticDoc, elem: Id, function: &str) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    if !is_call_of(doc, elem, &[function.as_bytes()]) || !is_in_void_context(doc, elem)? {
        return Ok(Vec::new());
    }
    Ok(found(format!("\"{function}\" used in void context"), elem))
}

/// `ProhibitAutoloading`.
fn prohibit_autoloading(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    if critic.doc.sub_name(elem) != b"AUTOLOAD" {
        return Vec::new();
    }
    found("AUTOLOAD method declared", elem)
}

/// `ProhibitExplicitISA`.
fn prohibit_explicit_isa(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    if critic.doc.text(elem) != b"@ISA" {
        return Vec::new();
    }
    found("@ISA used instead of \"use parent\"", elem)
}

/// `ProtectPrivateVars`: `m{ \w::_\w+ \z }xms`.
fn protect_private_vars(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let text = critic.doc.text(elem);
    let tail = text
        .iter()
        .rev()
        .take_while(|&&c| super::ppi::is_word(c))
        .count();
    // `_\w+` at the end, `\w::` before it: the word run at the end starts
    // with `_` somewhere and has at least one word character after it.
    let run = &text[text.len() - tail..];
    let hit = (0..run.len()).any(|i| {
        run[i] == b'_' && i + 1 < run.len() && {
            let before = text.len() - tail + i;
            before >= 3
                && &text[before - 2..before] == b"::"
                && super::ppi::is_word(text[before - 3])
        }
    });
    if !hit {
        return Vec::new();
    }
    found("Private variable used", elem)
}

/// `RequireQuotedHeredocTerminator`: `\A << ~? \s* ["'] .* ['"] \z`.
fn require_quoted_heredoc_terminator(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let text = critic.doc.text(elem);
    let quoted = text.strip_prefix(b"<<").is_some_and(|rest| {
        let rest = rest.strip_prefix(b"~").unwrap_or(rest);
        let rest = &rest[rest
            .iter()
            .take_while(|&&c| super::ppi::is_space(c))
            .count()..];
        rest.len() >= 2
            && matches!(rest[0], b'"' | b'\'')
            && matches!(rest[rest.len() - 1], b'"' | b'\'')
    });
    if quoted {
        return Vec::new();
    }
    found("Heredoc terminator must be quoted", elem)
}

/// `ProhibitSpecialLiteralHeredocTerminator`.
fn prohibit_special_literal_heredoc_terminator(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let text = critic.doc.text(elem);
    // `s{ \A << ~? \s* (["']?) (.*) \1 \z }{$2}xms`.
    let terminator = text.strip_prefix(b"<<").map_or_else(
        || text.to_vec(),
        |rest| {
            let rest = rest.strip_prefix(b"~").unwrap_or(rest);
            let rest = &rest[rest
                .iter()
                .take_while(|&&c| super::ppi::is_space(c))
                .count()..];
            match rest.first() {
                Some(&q @ (b'"' | b'\'')) if rest.len() >= 2 && rest[rest.len() - 1] == q => {
                    rest[1..rest.len() - 1].to_vec()
                }
                _ => rest.to_vec(),
            }
        },
    );
    if !matches!(
        terminator.as_slice(),
        b"__FILE__" | b"__LINE__" | b"__PACKAGE__" | b"__END__" | b"__DATA__"
    ) {
        return Vec::new();
    }
    let mut out = found("Heredoc terminator must not be a special literal", elem);
    let mut expl = b"Used \"".to_vec();
    expl.extend_from_slice(&terminator);
    expl.extend_from_slice(b"\" as heredoc terminator");
    out[0].explanation = Some(expl);
    out
}

/// `ProhibitJoinedReadline`.
fn prohibit_joined_readline(critic: &CriticDoc, elem: Id) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    if !is_call_of(doc, elem, &[b"join"]) {
        return Ok(Vec::new());
    }
    for arg in parse_arg_list(doc, elem).iter().skip(1) {
        let nodes: &[Node] = match arg {
            Arg::Nodes(Some(nodes)) => nodes,
            Arg::Nodes(None) => &[],
            Arg::Elem(_) => return Err("Not an ARRAY reference".to_string()),
        };
        if nodes.iter().any(|n| n.isa(doc, Class::QuoteLikeReadline)) {
            return Ok(found(
                "Use \"local $/ = undef\" or Path::Tiny instead of joined readline",
                elem,
            ));
        }
    }
    Ok(Vec::new())
}

/// `ProhibitUnrestrictedNoCritic`.
fn prohibit_unrestricted_no_critic(critic: &CriticDoc) -> Vec<Found> {
    critic
        .annotations
        .iter()
        .filter(|&&(_, all)| all)
        .flat_map(|&(comment, _)| found("Unrestricted '## no critic' annotation", comment))
        .collect()
}

/// `RequireInitializationForLocalVars`.
fn require_initialization_for_local_vars(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    if doc.declaration_type(elem, true).as_deref() != Some(b"local") {
        return Vec::new();
    }
    let initialized = doc
        .find_first(elem, |d, e| {
            Some(d.isa(e, Class::Operator) && d.text(e) == b"=")
        })
        .is_some();
    if initialized {
        return Vec::new();
    }
    found("\"local\" variable not initialized", elem)
}

/// `ProhibitVersionStrings`.
fn prohibit_version_strings(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let module = doc.include_module(elem);
    let version = if module.is_empty() || module == b"0" {
        doc.schild(elem, 1)
    } else {
        if module == b"lib" {
            return Vec::new();
        }
        doc.include_module_version(elem)
    };
    if !version.is_some_and(|v| doc.isa(v, Class::NumberVersion)) {
        return Vec::new();
    }
    found("Version string used", elem)
}

/// `RequireCheckedOpen`.
fn require_checked_open(
    settings: &Settings,
    critic: &CriticDoc,
    elem: Id,
) -> Result<Vec<Found>, Fatal> {
    if critic.doc.text(elem) != b"open"
        || !is_unchecked_call(critic, elem, &settings.harsh.autodie_modules)?
    {
        return Ok(Vec::new());
    }
    Ok(found("Return value of \"open\" ignored", elem))
}

/// `is_unchecked_call`.
fn is_unchecked_call(
    critic: &CriticDoc,
    elem: Id,
    autodie_modules: &HashSet<Vec<u8>>,
) -> Result<bool, Fatal> {
    let doc = &critic.doc;
    if !is_function_call(doc, elem) || doc.sprevious_sibling(elem).is_some() {
        return Ok(false);
    }
    if let Some(statement) = doc.statement(elem) {
        let or = doc.find_first(statement, |d, e| {
            Some(d.isa(e, Class::Operator) && matches!(d.text(e), b"or" | b"||"))
        });
        if or.is_some() {
            return Ok(false);
        }
        if let Some(parent) = doc.parent(statement) {
            if doc.isa(parent, Class::StructureCondition)
                || doc.isa(parent, Class::StructureConstructor)
            {
                return Ok(false);
            }
            if doc.isa(parent, Class::StructureList) && doc.sprevious_sibling(parent).is_some() {
                return Ok(false);
            }
        }
    }
    Ok(!is_fatal(critic, elem, autodie_modules)?)
}

/// `$node->[0]`, which Perl calls a method on.
fn first_node(arg: &Arg) -> Result<&Node, Fatal> {
    arg.first()?
        .ok_or_else(|| "Can't call method \"isa\" on an undefined value".to_string())
}

/// `_is_fatal`.
fn is_fatal(
    critic: &CriticDoc,
    elem: Id,
    autodie_modules: &HashSet<Vec<u8>>,
) -> Result<bool, Fatal> {
    let doc = &critic.doc;
    let name = doc.text(elem);
    for &include in critic.find(Class::StatementInclude) {
        if doc.include_type(include).as_deref() != Some(b"use") {
            continue;
        }
        let module = doc.include_module(include);
        if module == b"Fatal" || module == b"Fatal::Exception" {
            let Some(word) = doc.schild(include, 1) else {
                continue;
            };
            let args = parse_arg_list(doc, word);
            let skip = usize::from(module == b"Fatal::Exception");
            for arg in args.iter().skip(skip) {
                let node = first_node(arg)?;
                if node.isa(doc, Class::Quote) && node.string(doc) == name {
                    return Ok(true);
                }
            }
        } else if doc.include_pragma(include) == b"autodie" || autodie_modules.contains(&module) {
            return is_covered_by_autodie(doc, elem, include);
        }
    }
    Ok(false)
}

/// autodie's `:io`.
const AUTODIE_IO: &[&str] = &[
    "accept",
    "bind",
    "binmode",
    "chdir",
    "chmod",
    "close",
    "closedir",
    "connect",
    "dbmclose",
    "dbmopen",
    "fcntl",
    "fileno",
    "flock",
    "getsockopt",
    "ioctl",
    "link",
    "listen",
    "mkdir",
    "msgctl",
    "msgget",
    "msgrcv",
    "msgsnd",
    "open",
    "opendir",
    "pipe",
    "read",
    "readlink",
    "recv",
    "rename",
    "rmdir",
    "seek",
    "semctl",
    "semget",
    "semop",
    "send",
    "setsockopt",
    "shmctl",
    "shmget",
    "shmread",
    "shutdown",
    "socketpair",
    "symlink",
    "sysopen",
    "sysread",
    "sysseek",
    "syswrite",
    "truncate",
    "umask",
    "unlink",
];
/// autodie's `:default`.
const AUTODIE_DEFAULT: &[&str] = &[
    "accept",
    "bind",
    "binmode",
    "chdir",
    "chmod",
    "close",
    "closedir",
    "connect",
    "dbmclose",
    "dbmopen",
    "fcntl",
    "fileno",
    "flock",
    "fork",
    "getsockopt",
    "ioctl",
    "link",
    "listen",
    "mkdir",
    "msgctl",
    "msgget",
    "msgrcv",
    "msgsnd",
    "open",
    "opendir",
    "pipe",
    "read",
    "readlink",
    "recv",
    "rename",
    "rmdir",
    "seek",
    "semctl",
    "semget",
    "semop",
    "send",
    "setsockopt",
    "shmctl",
    "shmget",
    "shmread",
    "shutdown",
    "socketpair",
    "symlink",
    "sysopen",
    "sysread",
    "sysseek",
    "syswrite",
    "truncate",
    "umask",
    "unlink",
];
/// autodie's `:all`.
const AUTODIE_ALL: &[&str] = &[
    "accept",
    "bind",
    "binmode",
    "chdir",
    "chmod",
    "close",
    "closedir",
    "connect",
    "dbmclose",
    "dbmopen",
    "exec",
    "fcntl",
    "fileno",
    "flock",
    "fork",
    "getsockopt",
    "ioctl",
    "link",
    "listen",
    "mkdir",
    "msgctl",
    "msgget",
    "msgrcv",
    "msgsnd",
    "open",
    "opendir",
    "pipe",
    "read",
    "readlink",
    "recv",
    "rename",
    "rmdir",
    "seek",
    "semctl",
    "semget",
    "semop",
    "send",
    "setsockopt",
    "shmctl",
    "shmget",
    "shmread",
    "shutdown",
    "socketpair",
    "symlink",
    "sysopen",
    "sysread",
    "sysseek",
    "system",
    "syswrite",
    "truncate",
    "umask",
    "unlink",
];

/// The builtins an autodie argument makes fatal.
fn autodie_builtins(argument: &[u8]) -> &'static [&'static str] {
    match argument {
        b":threads" => &["fork"],
        b":system" => &["exec", "system"],
        b":dbm" => &["dbmclose", "dbmopen"],
        b":semaphore" => &["semctl", "semget", "semop"],
        b":shm" => &["shmctl", "shmget", "shmread"],
        b":msg" => &["msgctl", "msgget", "msgrcv", "msgsnd"],
        b":file" => &[
            "binmode", "chmod", "close", "fcntl", "fileno", "flock", "ioctl", "open", "sysopen",
            "truncate",
        ],
        b":filesys" => &[
            "chdir", "closedir", "link", "mkdir", "opendir", "readlink", "rename", "rmdir",
            "symlink", "umask", "unlink",
        ],
        b":ipc" => &[
            "msgctl", "msgget", "msgrcv", "msgsnd", "pipe", "semctl", "semget", "semop", "shmctl",
            "shmget", "shmread",
        ],
        b":socket" => &[
            "accept",
            "bind",
            "connect",
            "getsockopt",
            "listen",
            "recv",
            "send",
            "setsockopt",
            "shutdown",
            "socketpair",
        ],
        b":io" => AUTODIE_IO,
        b":default" => AUTODIE_DEFAULT,
        b":all" => AUTODIE_ALL,
        // Each builtin maps to itself.
        other => AUTODIE_ALL
            .iter()
            .find(|b| b.as_bytes() == other)
            .map_or(&[], std::slice::from_ref),
    }
}

/// `_is_covered_by_autodie`.
fn is_covered_by_autodie(doc: &Doc, elem: Id, include: Id) -> Result<bool, Fatal> {
    let name = doc.text(elem);
    let covers = |argument: &[u8]| {
        autodie_builtins(argument)
            .iter()
            .any(|b| b.as_bytes() == name)
    };
    let Some(autodie) = doc.schild(include, 1) else {
        return Ok(covers(b":default"));
    };
    let mut args = parse_arg_list(doc, autodie);
    if first_arg(doc, autodie).is_some_and(|f| doc.isa(f, Class::Number)) && !args.is_empty() {
        args.remove(0);
    }
    if args.is_empty() {
        return Ok(covers(b":default"));
    }
    for arg in &args {
        let node = arg
            .first()?
            .ok_or_else(|| "Can't call method \"string\" on an undefined value".to_string())?;
        if !node.isa(doc, Class::Quote) {
            return Err(format!(
                "Can't locate object method \"string\" via package \"{}\"",
                node.elem()
                    .map_or("PPI::Token::Quote::Single", |id| doc.class(id).name())
            ));
        }
        if covers(&node.string(doc)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `RequireSimpleSortBlock`.
fn require_simple_sort_block(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    if !is_call_of(doc, elem, &[b"sort"]) {
        return Vec::new();
    }
    let Some(mut arg) = doc.snext_sibling(elem) else {
        return Vec::new();
    };
    if doc.isa(arg, Class::StructureList) {
        let Some(child) = doc.schild(arg, 0) else {
            return Vec::new();
        };
        arg = child;
        if doc.isa(arg, Class::StatementExpression) {
            let Some(child) = doc.schild(arg, 0) else {
                return Vec::new();
            };
            arg = child;
        }
    }
    if !doc.isa(arg, Class::StructureBlock) || doc.schildren(arg).len() <= 1 {
        return Vec::new();
    }
    found("Sort blocks should have a single statement", elem)
}

/// `ProhibitBacktickOperators`.
fn prohibit_backtick_operators(
    settings: &Settings,
    critic: &CriticDoc,
    elem: Id,
) -> Result<Vec<Found>, Fatal> {
    if !settings.harsh.only_in_void_context {
        return Ok(found("Backtick operator used", elem));
    }
    if !is_in_void_context(&critic.doc, elem)? {
        return Ok(Vec::new());
    }
    let mut out = found("Backtick operator used in void context", elem);
    out[0].explanation = Some(b"Assign result to a variable or use system() instead".to_vec());
    Ok(out)
}

/// Whether the file's highest explicit Perl version, if any, is at least
/// `minimum` (`prepare_to_scan_document`).
pub fn perl_at_least(critic: &CriticDoc, minimum: &Version) -> Result<bool, Fatal> {
    Ok(critic
        .highest_explicit_perl_version()?
        .is_none_or(|v| v >= *minimum))
}

/// `ProhibitLvalueSubstr`.
fn prohibit_lvalue_substr(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    if !is_call_of(doc, elem, &[b"substr"]) {
        return Vec::new();
    }
    let assignment = precedence_of(b"=").unwrap_or(0);
    let mut sib = elem;
    while let Some(next) = doc.snext_sibling(sib) {
        sib = next;
        if doc.isa(sib, Class::Operator) {
            let precedence = precedence_of(doc.text(sib)).unwrap_or(0);
            if assignment < precedence {
                return Vec::new();
            }
            if assignment == precedence {
                return found("Lvalue form of \"substr\" used", sib);
            }
        }
    }
    Vec::new()
}

/// `ProhibitShiftRef`.
fn prohibit_shift_ref(critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    if doc.text(elem) != b"shift" {
        return Vec::new();
    }
    let mut prev = doc.sprevious_sibling(elem);
    if prev.is_none()
        && let Some(statement) = doc.statement(elem)
        && let Some(block) = doc.parent(statement)
        && doc.isa(block, Class::StructureBlock)
    {
        prev = doc.sprevious_sibling(block);
    }
    if !prev.is_some_and(|p| doc.isa(p, Class::Cast) && doc.text(p) == b"\\") {
        return Vec::new();
    }
    found("\\shift used", elem)
}

/// `%LOGIC_OPS` and `%LOGIC_KEYWORDS` of `Perl::Critic::Utils::McCabe`.
fn is_logic(doc: &Doc, elem: Id) -> bool {
    if doc.isa(elem, Class::Word) {
        !is_hash_key(doc, elem)
            && matches!(
                doc.text(elem),
                b"if" | b"else" | b"elsif" | b"unless" | b"until" | b"while" | b"for" | b"foreach"
            )
    } else if doc.isa(elem, Class::Operator) {
        matches!(
            doc.text(elem),
            b"&&" | b"||" | b"||=" | b"&&=" | b"or" | b"and" | b"xor" | b"?" | b"<<=" | b">>="
        )
    } else {
        false
    }
}

/// `ProhibitExcessMainComplexity`: `calculate_mccabe_of_main`.
fn prohibit_excess_main_complexity(settings: &Settings, critic: &CriticDoc) -> Vec<Found> {
    let doc = &critic.doc;
    let count = doc
        .find(DOCUMENT, |d, e| {
            if d.isa(e, Class::StatementSub) {
                None
            } else {
                Some(is_logic(d, e))
            }
        })
        .len();
    let score = 1 + count;
    if score <= settings.harsh.max_mccabe {
        return Vec::new();
    }
    found(
        format!("Main code has high complexity score ({score})"),
        DOCUMENT,
    )
}

/// `ProhibitExcessComplexity`: `calculate_mccabe_of_sub`.
fn prohibit_excess_complexity(settings: &Settings, critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let score = 1 + doc.find(elem, |d, e| Some(is_logic(d, e))).len();
    if score <= settings.harsh.max_mccabe {
        return Vec::new();
    }
    let name = doc.sub_name(elem);
    let description = {
        // The name's bytes, as they are.
        let mut d = Vec::new();
        if name.is_empty() || name == b"0" {
            d.extend_from_slice(b"Anonymous subroutine");
        } else {
            d.extend_from_slice(b"Subroutine \"");
            d.extend_from_slice(&name);
            d.extend_from_slice(b"\"");
        }
        d.extend_from_slice(format!(" with high complexity score ({score})").as_bytes());
        d
    };
    found(description, elem)
}

/// `ProhibitCascadingIfElse`.
fn prohibit_cascading_if_else(
    settings: &Settings,
    critic: &CriticDoc,
    elem: Id,
) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    if doc.compound_type(elem)? != Some("if") {
        return Ok(Vec::new());
    }
    let elsifs = doc
        .schildren(elem)
        .into_iter()
        .filter(|&c| doc.isa(c, Class::Word) && doc.text(c) == b"elsif")
        .count();
    if elsifs <= settings.harsh.max_elsif {
        return Ok(Vec::new());
    }
    Ok(found("Cascading if-elsif chain", elem))
}

/// `ProhibitDeepNests`.
fn prohibit_deep_nests(settings: &Settings, critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let mut nests = 1;
    let mut cursor = elem;
    while let Some(parent) = doc.parent(cursor) {
        if doc.isa(parent, Class::StatementCompound) {
            nests += 1;
        }
        cursor = parent;
    }
    if nests <= settings.harsh.max_nests {
        return Vec::new();
    }
    found("Code structure is deeply nested", elem)
}

/// `ProhibitComplexMappings`.
fn prohibit_complex_mappings(settings: &Settings, critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    if !is_call_of(doc, elem, &[b"map"]) {
        return Vec::new();
    }
    let Some(mut arg) = doc.snext_sibling(elem) else {
        return Vec::new();
    };
    if doc.isa(arg, Class::StructureList) {
        let Some(child) = doc.schild(arg, 0) else {
            return Vec::new();
        };
        arg = child;
        if doc.isa(arg, Class::StatementExpression) {
            let Some(child) = doc.schild(arg, 0) else {
                return Vec::new();
            };
            arg = child;
        }
    }
    if !doc.isa(arg, Class::StructureBlock) {
        return Vec::new();
    }
    let statements = doc.schildren(arg);
    if settings.harsh.max_statements >= statements.len()
        && !statements
            .iter()
            .any(|&s| doc.isa(s, Class::StatementCompound))
    {
        return Vec::new();
    }
    found("Map blocks should have a single statement", elem)
}

/// `$NON_LEADING_TAB_REGEX`, `^ .* \S+ \t` (`/xms`): a tab right after
/// a non-space character.
fn has_non_leading_tab(text: &[u8]) -> bool {
    text.windows(2)
        .any(|w| w[1] == b'\t' && !matches!(w[0], b' ' | b'\t' | b'\n' | b'\r' | 0x0c | 0x0b))
}

/// `ProhibitHardTabs`.
fn prohibit_hard_tabs(settings: &Settings, critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let text = doc.text(elem);
    if !text.contains(&b'\t') {
        return Vec::new();
    }
    if doc
        .parent(elem)
        .is_some_and(|p| doc.isa(p, Class::StatementData))
    {
        return Vec::new();
    }
    if settings.harsh.allow_leading_tabs {
        if doc.location(elem).is_some_and(|l| l.character == 1) {
            return Vec::new();
        }
        let extended = (doc.isa(elem, Class::Regexp) || doc.isa(elem, Class::QuoteLikeRegexp))
            && EXTENDED_MODIFIERS.is_match(text);
        if (extended || doc.isa(elem, Class::QuoteLikeWords)) && !has_non_leading_tab(text) {
            return Vec::new();
        }
    }
    found("Hard tabs used", elem)
}

/// `m{\b [gimso]* x [gimso]* $}xms`.
static EXTENDED_MODIFIERS: std::sync::LazyLock<regex::bytes::Regex> =
    std::sync::LazyLock::new(|| {
        regex::bytes::Regex::new(r"(?-u)(?m)\b[gimso]*x[gimso]*$").expect("a valid pattern")
    });

/// `ProhibitReusedNames`.
fn prohibit_reused_names(settings: &Settings, critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let is_local = |e: Id| doc.declaration_type(e, true).as_deref() == Some(b"local");
    if is_local(elem) {
        return Vec::new();
    }
    let mut names: Vec<Vec<u8>> = our_variables(doc, elem)
        .into_iter()
        .filter(|n| !settings.harsh.reused_allow.contains(n))
        .collect();
    let mut out = Vec::new();
    let mut outer = elem;
    while !names.is_empty() {
        let Some(up) = doc.sprevious_sibling(outer).or_else(|| doc.parent(outer)) else {
            break;
        };
        outer = up;
        if doc.isa(outer, Class::StatementVariable) && !is_local(outer) {
            let vars: HashSet<Vec<u8>> = our_variables(doc, outer).into_iter().collect();
            let (hits, rest): (Vec<_>, Vec<_>) = names.into_iter().partition(|n| vars.contains(n));
            names = rest;
            for hit in hits {
                let mut description = b"Reused variable name in lexical scope: ".to_vec();
                description.extend_from_slice(&hit);
                out.extend(found(description, elem));
            }
        }
    }
    out
}

/// `RequireTestLabels`.
fn require_test_labels(settings: &Settings, critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let position = match doc.text(elem) {
        b"pass" | b"fail" => 0,
        b"ok" => 1,
        b"is" | b"isnt" | b"like" | b"unlike" | b"is_deeply" => 2,
        b"cmp_ok" => 3,
        _ => return Vec::new(),
    };
    if !is_function_call(doc, elem) {
        return Vec::new();
    }
    let has_test_more = critic.find(Class::StatementInclude).iter().any(|&include| {
        settings
            .harsh
            .test_modules
            .contains(&doc.include_module(include))
    });
    if !has_test_more || parse_arg_list(doc, elem).len() > position {
        return Vec::new();
    }
    found("Test without a label", elem)
}

/// `ProhibitConditionalUseStatements`.
fn prohibit_conditional_use_statements(critic: &CriticDoc, elem: Id) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    let module = doc.include_module(elem);
    if doc.include_type(elem).as_deref() != Some(b"use")
        || !doc.include_pragma(elem).is_empty()
        || module.is_empty()
        || module == b"0"
    {
        return Ok(Vec::new());
    }
    let mut cursor = elem;
    while let Some(parent) = doc.parent(cursor) {
        cursor = parent;
        if cursor == DOCUMENT {
            break;
        }
        if doc.isa(cursor, Class::StatementCompound)
            && doc.compound_type(cursor)? != Some("continue")
        {
            return Ok(found("Conditional \"use\" statement", elem));
        }
        if doc.isa(cursor, Class::Statement) {
            let first = doc
                .first_element(cursor)
                .ok_or_else(|| "Can't call method \"isa\" on an undefined value".to_string())?;
            if doc.isa(first, Class::Word) && doc.text(first) == b"eval" {
                return Ok(found("Conditional \"use\" statement", elem));
            }
        }
        if doc.isa(cursor, Class::StructureBlock)
            && let Some(prev) = doc.sprevious_sibling(cursor)
            && doc.isa(prev, Class::Word)
            && doc.text(prev) == b"do"
        {
            if doc
                .snext_sibling(cursor)
                .is_some_and(|n| doc.isa(n, Class::Word))
            {
                return Ok(found("Conditional \"use\" statement", elem));
            }
            if doc.sprevious_sibling(prev).is_some_and(|op| {
                doc.isa(op, Class::Operator)
                    && matches!(doc.text(op), b"||" | b"&&" | b"or" | b"and")
            }) {
                return Ok(found("Conditional \"use\" statement", elem));
            }
        }
    }
    Ok(Vec::new())
}

/// `m/ (\w+) \z /xms`: the word characters a name ends with.
fn trailing_word(text: &[u8]) -> Option<&[u8]> {
    let n = text
        .iter()
        .rev()
        .take_while(|&&c| super::ppi::is_word(c))
        .count();
    (n > 0).then(|| &text[text.len() - n..])
}

/// `ProhibitAmbiguousNames`.
fn prohibit_ambiguous_names(settings: &Settings, critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let message = |what: &str, name: &[u8]| {
        let mut d = format!("Ambiguously named {what} \"").into_bytes();
        d.extend_from_slice(name);
        d.push(b'"');
        d
    };
    if doc.isa(elem, Class::StatementSub) {
        for word in doc.schildren(elem) {
            if !doc.isa(word, Class::Word) {
                continue;
            }
            if let Some(name) = trailing_word(doc.text(word))
                && settings.harsh.ambiguous_forbid.contains(name)
            {
                return found(message("subroutine", name), elem);
            }
        }
        return Vec::new();
    }
    let mut out = Vec::new();
    for symbol in doc.find(elem, |d, e| Some(d.isa(e, Class::Symbol))) {
        if let Some(name) = trailing_word(doc.text(symbol))
            && settings.harsh.ambiguous_forbid.contains(name)
        {
            out.extend(found(message("variable", name), elem));
        }
    }
    out
}

/// `_all_upcase`.
fn all_upcase<'a>(mut names: impl Iterator<Item = &'a [u8]>) -> bool {
    names.all(|n| !n.iter().any(u8::is_ascii_lowercase))
}

/// `ProhibitPackageVars`.
fn prohibit_package_vars(settings: &Settings, critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let hit = if doc.isa(elem, Class::Symbol) {
        // `\A [@\$%] (.*) :: (\w+) \z`.
        let text = doc.text(elem);
        let name = trailing_word(text).filter(|_| matches!(text.first(), Some(b'@' | b'$' | b'%')));
        name.is_some_and(|name| {
            let end = text.len() - name.len();
            // The name's `\w+` may start later than the trailing word run
            // when the run itself contains `::`; it cannot (`:` is not a
            // word character), so the package ends right before it.
            end >= 3
                && &text[end - 2..end] == b"::"
                && !all_upcase(std::iter::once(name))
                && !settings.harsh.packages.contains(&text[1..end - 2])
        })
    } else if doc.isa(elem, Class::StatementVariable) {
        doc.declaration_type(elem, true).as_deref() == Some(b"our") && {
            let variables = our_variables(doc, elem);
            !all_upcase(variables.iter().map(Vec::as_slice))
        }
    } else {
        doc.include_pragma(elem) == b"vars" && {
            let content = doc.content(elem);
            let names = sigil_names(&content);
            !names.is_empty() && !all_upcase(names.into_iter())
        }
    };
    if !hit {
        return Vec::new();
    }
    found("Package variable declared or used", elem)
}

/// `m{ [@\$%&] (\w+) }gxms`.
fn sigil_names(content: &[u8]) -> Vec<&[u8]> {
    let mut names = Vec::new();
    let mut i = 0;
    while i < content.len() {
        if matches!(content[i], b'@' | b'$' | b'%' | b'&') {
            let n = content[i + 1..]
                .iter()
                .take_while(|&&c| super::ppi::is_word(c))
                .count();
            if n > 0 {
                names.push(&content[i + 1..=i + n]);
                i += n + 1;
                continue;
            }
        }
        i += 1;
    }
    names
}

/// `ProhibitNegativeExpressionsInUnlessAndUntilConditions`.
fn prohibit_negative_expressions(critic: &CriticDoc, token: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let keyword = doc.text(token);
    if !matches!(keyword, b"until" | b"unless")
        || is_hash_key(doc, token)
        || is_subroutine_name(doc, token)
        || is_method_call(doc, token)
        || is_included_module_name(doc, token)
    {
        return Vec::new();
    }
    let is_negative = |d: &Doc, e: Id| {
        d.isa(e, Class::Operator)
            && matches!(
                d.text(e),
                b"!" | b"not"
                    | b"!~"
                    | b"ne"
                    | b"!="
                    | b"<"
                    | b">"
                    | b"<="
                    | b">="
                    | b"<=>"
                    | b"lt"
                    | b"gt"
                    | b"le"
                    | b"ge"
                    | b"cmp"
            )
    };
    let Some(statement) = doc.statement(token) else {
        return Vec::new();
    };
    let elements = if doc.isa(statement, Class::StatementCompound) {
        match doc.snext_sibling(token) {
            Some(c) if doc.isa(c, Class::StructureCondition) => vec![c],
            _ => Vec::new(),
        }
    } else {
        let mut elements = Vec::new();
        let mut cursor = token;
        while let Some(next) = doc.snext_sibling(cursor) {
            if doc.content(next) == b";" {
                break;
            }
            elements.push(next);
            cursor = next;
        }
        elements
    };
    let mut out = Vec::new();
    for element in elements {
        let operators = if doc.class(element).is_node() {
            doc.find(element, |d, e| Some(is_negative(d, e)))
        } else if is_negative(doc, element) {
            vec![element]
        } else {
            Vec::new()
        };
        for operator in operators {
            let mut d = b"Found \"".to_vec();
            d.extend_from_slice(doc.text(operator));
            d.extend_from_slice(b"\" in condition for an \"");
            d.extend_from_slice(keyword);
            d.push(b'"');
            out.extend(found(d, token));
        }
    }
    out
}

/// `ProhibitManyArgs`.
fn prohibit_many_args(
    settings: &Settings,
    critic: &CriticDoc,
    elem: Id,
) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    let Some(block) = doc
        .schild(elem, -1)
        .filter(|&b| doc.isa(b, Class::StructureBlock))
    else {
        return Ok(Vec::new());
    };
    let skip_object = settings.harsh.many_args.skip_object;
    let count = match sub_prototype(doc, elem).filter(|p| !p.is_empty() && p != b"0") {
        Some(prototype) if prototype.iter().any(u8::is_ascii_alphabetic) => {
            let mut signature = prototype.as_slice();
            if skip_object {
                for invocant in [b"$class".as_slice(), b"$self"] {
                    if let Some(rest) = signature.strip_prefix(invocant) {
                        signature = rest.strip_prefix(b",").unwrap_or(rest);
                        break;
                    }
                }
            }
            signature
                .iter()
                .filter(|&&c| matches!(c, b'$' | b'@' | b'%'))
                .count()
        }
        Some(prototype) => {
            // `s/ \\ [[] .*? []] /*/smxg`.
            let mut grouped = Vec::new();
            let mut i = 0;
            while i < prototype.len() {
                if prototype[i..].starts_with(b"\\[")
                    && let Some(close) = prototype[i + 2..].iter().position(|&c| c == b']')
                {
                    grouped.push(b'*');
                    i += close + 3;
                    continue;
                }
                grouped.push(prototype[i]);
                i += 1;
            }
            grouped
                .iter()
                .filter(|&&c| matches!(c, b'$' | b'@' | b'%' | b'&' | b'*' | b'_' | b'+'))
                .count()
        }
        None => count_args(doc, skip_object, &doc.schildren(block))?,
    };
    if settings.harsh.many_args.max_arguments >= count {
        return Ok(Vec::new());
    }
    Ok(found("Too many arguments", elem))
}

/// `_count_args`.
fn count_args(doc: &Doc, skip_object: bool, statements: &[Id]) -> Result<usize, Fatal> {
    let Some((&statement, rest)) = statements.split_first() else {
        return Ok(0);
    };
    let mut elements = doc.schildren(statement);
    let mut operand = elements.pop();
    while operand.is_some_and(|o| doc.isa(o, Class::StructureToken) && doc.text(o) == b";") {
        operand = elements.pop();
    }
    let Some(operand) = operand else {
        return Ok(0);
    };
    let Some(operator) = elements.pop() else {
        return Ok(0);
    };
    if !doc.isa(operator, Class::Operator) || doc.text(operator) != b"=" {
        return Ok(0);
    }
    if doc.isa(operand, Class::Magic) && doc.text(operand) == b"@_" {
        return count_list_elements(doc, skip_object, &mut elements);
    }
    if doc.isa(operand, Class::Word) && doc.text(operand) == b"shift" {
        let first = if skip_object {
            usize::from(!is_object_arg(doc, elements.pop().map(Node::Elem).as_ref()))
        } else {
            1
        };
        return Ok(first + count_args(doc, false, rest)?);
    }
    Ok(0)
}

/// `_count_list_elements`.
fn count_list_elements(
    doc: &Doc,
    skip_object: bool,
    elements: &mut Vec<Id>,
) -> Result<usize, Fatal> {
    let Some(list) = elements.pop() else {
        return Ok(0);
    };
    if !doc.isa(list, Class::StructureList) {
        return Ok(0);
    }
    let mut inner = doc.schildren(list);
    if inner.len() == 1 && doc.isa(inner[0], Class::StatementExpression) {
        inner = doc.schildren(inner[0]);
    }
    let nodes: Vec<Node> = inner.into_iter().map(Node::Elem).collect();
    let args = super::utils::split_nodes_on_comma(doc, &nodes);
    if !skip_object || args.is_empty() {
        return Ok(args.len());
    }
    let Arg::Nodes(Some(first)) = &args[0] else {
        return Err("Can't use an undefined value as an ARRAY reference".to_string());
    };
    if first.len() != 1 {
        return Ok(args.len());
    }
    Ok(args.len() - usize::from(is_object_arg(doc, first.first())))
}

/// `_is_object_arg`.
fn is_object_arg(doc: &Doc, symbol: Option<&Node>) -> bool {
    symbol.is_some_and(|s| {
        s.isa(doc, Class::Symbol) && matches!(s.content(doc).as_slice(), b"$self" | b"$class")
    })
}

/// `ProhibitMismatchedOperators`: whether a token suits numbers and
/// strings (`_get_token_compatibility`).
fn token_compatibility(doc: &Doc, elem: Id) -> Option<[bool; 2]> {
    if is_file_operator(doc, Some(elem)) {
        return Some([true, false]);
    }
    if doc.isa(elem, Class::Number) {
        Some([true, false])
    } else if doc.isa(elem, Class::Symbol) {
        Some([true, true])
    } else if doc.isa(elem, Class::Quote) {
        Some([false, true])
    } else {
        None
    }
}

/// `_is_file_operator`.
fn is_file_operator(doc: &Doc, elem: Option<Id>) -> bool {
    elem.is_some_and(|e| {
        doc.isa(e, Class::Operator)
            && matches!(
                doc.text(e),
                b"-r"
                    | b"-w"
                    | b"-x"
                    | b"-o"
                    | b"-R"
                    | b"-W"
                    | b"-X"
                    | b"-O"
                    | b"-e"
                    | b"-z"
                    | b"-s"
                    | b"-f"
                    | b"-d"
                    | b"-l"
                    | b"-p"
                    | b"-S"
                    | b"-b"
                    | b"-c"
                    | b"-t"
                    | b"-u"
                    | b"-g"
                    | b"-k"
                    | b"-T"
                    | b"-B"
                    | b"-M"
                    | b"-A"
            )
    })
}

/// `%OPERATOR_TYPES`: 0 numeric, 1 string.
const fn operator_type(op: &[u8]) -> Option<usize> {
    match op {
        b"==" | b"!=" | b">" | b">=" | b"<" | b"<=" | b"+" | b"-" | b"*" | b"/" | b"+=" | b"-="
        | b"*=" | b"/=" => Some(0),
        b"eq" | b"ne" | b"lt" | b"gt" | b"le" | b"ge" | b"." | b".=" => Some(1),
        _ => None,
    }
}

/// `ProhibitMismatchedOperators`.
fn prohibit_mismatched_operators(critic: &CriticDoc, elem: Id) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    let mut text = doc.text(elem).to_vec();
    if operator_type(&text).is_none() {
        return Ok(Vec::new());
    }
    // `_get_potential_leading_operator`.
    let Some(mut leading) = doc.sprevious_sibling(elem) else {
        return Ok(Vec::new());
    };
    if token_compatibility(doc, leading).is_some()
        && let Some(previous) = doc.sprevious_sibling(leading)
        && is_file_operator(doc, Some(previous))
    {
        leading = previous;
    }
    let Some(next) = doc.snext_sibling(elem) else {
        return Ok(Vec::new());
    };
    let after_operator = if doc.isa(next, Class::Operator) {
        text.extend_from_slice(doc.text(next));
        doc.snext_sibling(next)
    } else {
        Some(next)
    };
    let Some(kind) = operator_type(&text) else {
        return Ok(Vec::new());
    };
    let leading_compatibility = token_compatibility(doc, leading);
    // `_get_token_compatibility(undef)` calls `isa` on undef.
    let next = after_operator
        .ok_or_else(|| "Can't call method \"isa\" on an undefined value".to_string())?;
    let next_compatibility = token_compatibility(doc, next);
    if leading_compatibility.is_none_or(|c| c[kind]) && next_compatibility.is_none_or(|c| c[kind]) {
        return Ok(Vec::new());
    }
    if kind == 1 && leading_compatibility.is_some_and(|c| !c[kind]) && have_stringy_x(doc, leading)
    {
        return Ok(Vec::new());
    }
    if is_special_string_number_addition(doc, &text, leading, next, false) {
        return Ok(Vec::new());
    }
    Ok(found("Mismatched operator", elem))
}

/// `_have_stringy_x`.
fn have_stringy_x(doc: &Doc, elem: Id) -> bool {
    doc.sprevious_sibling(elem).is_some_and(|op| {
        doc.isa(op, Class::Operator) && doc.text(op) == b"x" && doc.sprevious_sibling(op).is_some()
    })
}

/// `_is_special_string_number_addion`.
fn is_special_string_number_addition(doc: &Doc, op: &[u8], a: Id, b: Id, recursive: bool) -> bool {
    if op == b"+"
        && matches!(
            doc.content(a).to_ascii_lowercase().as_slice(),
            b"'nan'" | b"'inf'" | b"'-inf'" | b"'+inf'"
        )
        && doc.isa(b, Class::Number)
        && perl_numify(&doc.content(b)) == 0.0
    {
        return true;
    }
    !recursive && is_special_string_number_addition(doc, op, b, a, true)
}

/// A string as Perl's `==` sees it: its longest leading decimal number,
/// after leading whitespace (0 where there is none).
fn perl_numify(s: &[u8]) -> f64 {
    let start = s.iter().take_while(|&&c| super::ppi::is_space(c)).count();
    let s = &s[start..];
    let mut end = usize::from(matches!(s.first(), Some(b'+' | b'-')));
    let digits = |from: usize| s[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let int = digits(end);
    end += int;
    let mut frac = 0;
    if s.get(end) == Some(&b'.') {
        frac = digits(end + 1);
        if int > 0 || frac > 0 {
            end += 1 + frac;
        }
    }
    if int == 0 && frac == 0 {
        let rest = s[end..].to_ascii_lowercase();
        if rest.starts_with(b"inf") {
            return if s.first() == Some(&b'-') {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            };
        }
        if rest.starts_with(b"nan") {
            return f64::NAN;
        }
        return 0.0;
    }
    if matches!(s.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(s.get(end + 1), Some(b'+' | b'-')));
        let exp = digits(end + 1 + sign);
        if exp > 0 {
            end += 1 + sign + exp;
        }
    }
    std::str::from_utf8(&s[..end])
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(0.0)
}

/// `is_ppi_simple_statement`: exactly one of these classes.
fn is_simple_statement(doc: &Doc, elem: Id) -> bool {
    matches!(
        doc.class(elem),
        Class::Statement
            | Class::StatementBreak
            | Class::StatementInclude
            | Class::StatementNull
            | Class::StatementPackage
            | Class::StatementVariable
    )
}

/// `get_next_element_in_same_simple_statement`.
fn next_element_in_same_simple_statement(doc: &Doc, elem: Id) -> Option<Id> {
    let mut element = Some(elem);
    while let Some(e) = element {
        let in_list = doc
            .parent(e)
            .is_some_and(|p| doc.isa(p, Class::StructureList));
        if is_simple_statement(doc, e) && !in_list {
            break;
        }
        if let Some(next) = doc.snext_sibling(e) {
            return Some(next);
        }
        element = doc.parent(e);
    }
    None
}

/// `get_previous_module_used_on_same_line`.
fn previous_module_used_on_same_line(doc: &Doc, elem: Id) -> Option<Id> {
    let line = doc.location(elem).map(|l| l.line);
    let mut element = elem;
    while !is_simple_statement(doc, element) {
        element = doc.parent(element)?;
    }
    while let Some(previous) = doc.sprevious_sibling(element) {
        element = previous;
        if doc.location(element).map(|l| l.line) != line {
            return None;
        }
        if doc.isa(element, Class::StatementInclude) {
            return doc.schild(element, 1);
        }
    }
    None
}

/// `[\w:]* ::` at the start of `text`: the longest run of word characters
/// and colons that two colons follow.
fn qualifier(text: &[u8]) -> Option<&[u8]> {
    let run = text
        .iter()
        .take_while(|&&c| super::ppi::is_word(c) || c == b':')
        .count();
    (0..run.saturating_sub(1))
        .rev()
        .find(|&k| text[k..].starts_with(b"::"))
        .map(|k| &text[..k])
}

static INTERPOLATED_PACKAGE: std::sync::LazyLock<regex::bytes::Regex> =
    std::sync::LazyLock::new(|| {
        regex::bytes::Regex::new(r"(?s-u)(?:\A|[^\\])(?:\\{2})*[@$]\{?([\w:]*)::")
            .expect("a valid pattern")
    });

/// `ProhibitComplexVersion`.
fn prohibit_complex_version(settings: &Settings, critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    if doc.text(elem) != b"$VERSION" {
        return Vec::new();
    }
    if next_element_in_same_simple_statement(doc, elem).is_none_or(|op| doc.content(op) != b"=") {
        return Vec::new();
    }
    // `_get_simple_statement`.
    let mut cursor = Some(elem);
    let mut statement = None;
    while let Some(s) = cursor {
        if is_simple_statement(doc, s) {
            match doc.parent(s) {
                Some(p) if doc.isa(p, Class::StructureList) => cursor = Some(p),
                _ => {
                    statement = Some(s);
                    break;
                }
            }
        } else {
            cursor = doc.parent(s);
        }
    }
    let Some(statement) = statement else {
        return Vec::new();
    };
    let violation = || found("$VERSION value should not come from outside module", elem);
    let mut local: HashSet<Vec<u8>> = critic
        .find(Class::StatementPackage)
        .iter()
        .map(|&p| doc.schild(p, 1).map(|n| doc.content(n)).unwrap_or_default())
        .collect();
    local.insert(b"main".to_vec());
    for symbol in doc.find(statement, |d, e| Some(d.isa(e, Class::Symbol))) {
        let canonical = super::policies::canonical_symbol(&doc.content(symbol));
        if matches!(canonical.first(), Some(b'@' | b'$' | b'%' | b'&'))
            && let Some(package) = qualifier(&canonical[1..])
            && !local.contains(package)
        {
            return violation();
        }
    }
    let strings = doc.find(statement, |d, e| {
        Some(d.isa(e, Class::QuoteDouble) || d.isa(e, Class::QuoteInterpolate))
    });
    for string in strings {
        let unquoted = doc.quote_string(string);
        for captures in INTERPOLATED_PACKAGE.captures_iter(&unquoted) {
            if !local.contains(captures.get(1).map_or(&b""[..], |m| m.as_bytes())) {
                return violation();
            }
        }
    }
    for word in doc.find(statement, |d, e| Some(d.isa(e, Class::Word))) {
        if let Some(package) = qualifier(doc.text(word))
            && !local.contains(package)
        {
            return violation();
        }
    }
    let Some(module) = previous_module_used_on_same_line(doc, elem) else {
        return Vec::new();
    };
    if doc.content(module) == b"version" && !settings.harsh.forbid_use_version {
        return Vec::new();
    }
    violation()
}

/// `ProtectPrivateSubs`.
fn protect_private_subs(settings: &Settings, critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let private = &settings.harsh.private_subs;
    let (Some(function), Some(super_call), Some(method)) =
        (&private.function, &private.super_call, &private.method)
    else {
        return Vec::new();
    };
    if doc
        .sprevious_sibling(elem)
        .is_some_and(|p| matches!(doc.content(p).as_slice(), b"package" | b"require" | b"use"))
    {
        return Vec::new();
    }
    let content = doc.text(elem);
    let private_function = (is_method_call(doc, elem) || is_function_call(doc, elem))
        && function.is_match(content)
        && !super_call.is_match(content)
        && !private.allow.contains(content);
    let private_method = || {
        if !method.is_match(content) {
            return false;
        }
        let Some(operator) = doc.sprevious_sibling(elem) else {
            return false;
        };
        if doc.content(operator) != b"->" {
            return false;
        }
        let Some(package) = doc.sprevious_sibling(operator) else {
            return false;
        };
        if !doc.isa(package, Class::Word) || matches!(doc.text(package), b"shift" | b"__PACKAGE__")
        {
            return false;
        }
        let mut qualified = doc.text(package).to_vec();
        qualified.extend_from_slice(b"::");
        qualified.extend_from_slice(content);
        !private.allow.contains(&qualified)
    };
    if !private_function && !private_method() {
        return Vec::new();
    }
    found("Private subroutine/method used", elem)
}

/// `ProhibitQuotesAsQuotelikeOperatorDelimiters`.
fn prohibit_quotes_as_quotelike_operator_delimiters(
    settings: &Settings,
    critic: &CriticDoc,
    elem: Id,
) -> Vec<Found> {
    let doc = &critic.doc;
    let text = doc.text(elem);
    let at = |i: usize| text.get(i).copied();
    let (operator, delimiter): (&[u8], Option<u8>) = match doc.class(elem) {
        Class::QuoteLiteral | Class::RegexpSubstitute => (text.get(..1).unwrap_or_default(), at(1)),
        Class::QuoteInterpolate
        | Class::QuoteLikeCommand
        | Class::QuoteLikeRegexp
        | Class::QuoteLikeWords => (text.get(..2).unwrap_or_default(), at(2)),
        Class::RegexpMatch if text.starts_with(b"m") => (b"m", at(1)),
        Class::RegexpMatch => (b"m", Some(b'/')),
        Class::RegexpTransliterate if text.starts_with(b"tr") => (b"tr", at(2)),
        Class::RegexpTransliterate => (b"y", at(1)),
        _ => return Vec::new(),
    };
    let (allowed, description) = match delimiter {
        Some(b'\'') => (
            &settings.harsh.quote_delimiters.single,
            "Single-quote used as quote-like operator delimiter",
        ),
        Some(b'"') => (
            &settings.harsh.quote_delimiters.double,
            "Double-quote used as quote-like operator delimiter",
        ),
        Some(b'`') => (
            &settings.harsh.quote_delimiters.back,
            "Back-quote (back-tick) used as quote-like operator delimiter",
        ),
        _ => return Vec::new(),
    };
    if allowed.contains(operator) {
        return Vec::new();
    }
    found(description, elem)
}

/// `RequireCarping`.
fn require_carping(settings: &Settings, critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let alternative: &[u8] = match doc.text(elem) {
        b"warn" => b"carp",
        b"die" => b"croak",
        _ => return Vec::new(),
    };
    if !is_function_call(doc, elem) {
        return Vec::new();
    }
    if settings.harsh.carping.allow_messages_ending_with_newlines && ends_in_newline(doc, elem) {
        return Vec::new();
    }
    if settings.harsh.carping.allow_in_main_unless_in_subroutine
        && !is_in_subroutine(doc, elem)
        && is_in_namespace_main(doc, elem)
    {
        return Vec::new();
    }
    let mut d = b"\"".to_vec();
    d.extend_from_slice(doc.text(elem));
    d.extend_from_slice(b"\" used instead of \"");
    d.extend_from_slice(alternative);
    d.push(b'"');
    found(d, elem)
}

fn is_simple_list_element_token(doc: &Doc, elem: Id) -> bool {
    doc.class(elem).is_token()
        && [
            Class::Number,
            Class::Word,
            Class::DashedWord,
            Class::Symbol,
            Class::Quote,
            Class::HereDoc,
        ]
        .into_iter()
        .any(|c| doc.isa(elem, c))
}

fn is_complex_expression_token(doc: &Doc, elem: Id) -> bool {
    doc.class(elem).is_token()
        && [
            Class::ArrayIndex,
            Class::QuoteLike,
            Class::Regexp,
            Class::Cast,
            Class::Label,
            Class::Separator,
            Class::Data,
            Class::End,
            Class::Prototype,
            Class::Attribute,
            Class::Unknown,
        ]
        .into_iter()
        .any(|c| doc.isa(elem, c))
}

/// `_last_flattened_argument_list_element_ends_in_newline`.
fn ends_in_newline(doc: &Doc, die_or_warn: Id) -> bool {
    let Some(last) = last_flattened_argument(doc, die_or_warn) else {
        return false;
    };
    if doc.isa(last, Class::Quote) {
        let string = doc.quote_string(last);
        string.ends_with(b"\n")
            || ((doc.isa(last, Class::QuoteDouble) || doc.isa(last, Class::QuoteInterpolate))
                && string.ends_with(b"\\n"))
    } else {
        doc.isa(last, Class::HereDoc)
    }
}

/// `_find_last_flattened_argument_list_element`.
fn last_flattened_argument(doc: &Doc, die_or_warn: Id) -> Option<Id> {
    // `_find_last_element_in_subexpression`.
    let mut candidate = None;
    let mut next = die_or_warn;
    while let Some(sibling) = doc.snext_sibling(next) {
        if doc.isa(sibling, Class::Word)
            && matches!(
                doc.text(sibling),
                b"if" | b"unless" | b"while" | b"until" | b"for" | b"foreach"
            )
        {
            break;
        }
        candidate = Some(sibling);
        next = sibling;
    }
    while let Some(c) = candidate {
        if is_simple_list_element_token(doc, c) || is_complex_expression_token(doc, c) {
            break;
        }
        if doc.isa(c, Class::StructureList) {
            candidate = plain_list_last_child(doc, c, die_or_warn);
        } else if !doc.class(c).is_token() {
            return None;
        } else {
            candidate = doc.sprevious_sibling(c);
        }
    }
    let candidate = candidate?;
    if is_complex_expression_token(doc, candidate) {
        return None;
    }
    if let Some(penultimate) = doc.sprevious_sibling(candidate) {
        if doc.isa(penultimate, Class::Operator) {
            if !matches!(doc.text(penultimate), b"," | b".") {
                return None;
            }
        } else if penultimate != die_or_warn {
            return None;
        }
    }
    Some(candidate)
}

/// `_determine_if_list_is_a_plain_list_and_get_last_child`.
fn plain_list_last_child(doc: &Doc, list: Id, die_or_warn: Id) -> Option<Id> {
    if let Some(prior) = doc.sprevious_sibling(list) {
        if doc.isa(prior, Class::Operator) {
            if doc.text(prior) != b"," {
                return None;
            }
        } else if prior != die_or_warn {
            return None;
        }
    }
    let children = doc.schildren(list);
    let [child] = children.as_slice() else {
        return None;
    };
    if !super::utils::is_expression_or_generic_statement(doc, *child) {
        return None;
    }
    doc.schildren(*child).last().copied()
}

/// `_is_element_contained_in_subroutine`.
fn is_in_subroutine(doc: &Doc, elem: Id) -> bool {
    let mut cursor = elem;
    while let Some(parent) = doc.parent(cursor) {
        cursor = parent;
        if doc.isa(parent, Class::StatementSub) {
            return true;
        }
        if doc.isa(parent, Class::StructureBlock)
            && doc
                .sprevious_sibling(parent)
                .is_some_and(|p| doc.isa(p, Class::Word) && doc.text(p) == b"sub")
        {
            return true;
        }
    }
    false
}

/// `_is_element_in_namespace_main`.
fn is_in_namespace_main(doc: &Doc, elem: Id) -> bool {
    let mut current = Some(elem);
    while let Some(mut c) = current {
        while let Some(prior) = doc.sprevious_sibling(c) {
            if doc.isa(prior, Class::StatementPackage) {
                return doc.package_namespace(prior) == b"main";
            }
            c = prior;
        }
        current = doc.parent(c);
    }
    true
}

fn is_comma(doc: &Doc, elem: Option<Id>) -> bool {
    elem.is_some_and(|e| doc.isa(e, Class::Operator) && matches!(doc.text(e), b"," | b"=>"))
}

/// `RequireCheckingReturnValueOfEval`.
fn require_checking_return_value_of_eval(
    critic: &CriticDoc,
    elem: Id,
) -> Result<Vec<Found>, Fatal> {
    let doc = &critic.doc;
    if doc.text(elem) != b"eval" {
        return Ok(Vec::new());
    }
    let Some(evaluated) = doc.snext_sibling(elem) else {
        return Ok(Vec::new());
    };
    let following = doc.snext_sibling(evaluated);
    let returned = doc
        .sprevious_sibling(elem)
        .is_some_and(|p| doc.isa(p, Class::Word) && doc.text(p) == b"return");
    if returned
        || is_in_right_hand_side_of_assignment(doc, elem)
        || is_in_postfix_expression(doc, elem)
        || is_in_condition_or_foreach_collection(doc, elem, following)?
        || scan_backwards_for_grep(doc, elem)
    {
        return Ok(Vec::new());
    }
    if let Some(f) = following
        && doc.isa(f, Class::Operator)
        && matches!(doc.text(f), b"||" | b"&&" | b"//" | b"or" | b"and" | b"?")
    {
        return Ok(Vec::new());
    }
    Ok(found("Return value of eval not tested.", elem))
}

/// `_grandparent_for_is_in_right_hand_side_of_assignment`.
fn list_or_constructor_grandparent(doc: &Doc, elem: Id) -> Option<Id> {
    let parent = doc.parent(elem)?;
    if !doc.isa(parent, Class::Statement) {
        return None;
    }
    let grandparent = doc.parent(parent)?;
    (doc.isa(grandparent, Class::StructureConstructor)
        || doc.isa(grandparent, Class::StructureList))
    .then_some(grandparent)
}

/// `_is_in_right_hand_side_of_assignment`.
fn is_in_right_hand_side_of_assignment(doc: &Doc, elem: Id) -> bool {
    let mut previous = doc
        .sprevious_sibling(elem)
        .or_else(|| list_or_constructor_grandparent(doc, elem));
    while let Some(base) = previous {
        let mut scan = Some(base);
        while let Some(p) = scan {
            if doc.isa(p, Class::Operator) {
                if doc.text(p).ends_with(b"=") {
                    return true;
                }
                if is_comma(doc, Some(p)) {
                    break;
                }
            }
            scan = doc.sprevious_sibling(p);
        }
        previous = list_or_constructor_grandparent(doc, base);
    }
    false
}

/// `_is_in_postfix_expression`.
fn is_in_postfix_expression(doc: &Doc, elem: Id) -> bool {
    let mut base = elem;
    loop {
        let mut previous = doc.sprevious_sibling(base);
        while let Some(p) = previous {
            if doc.isa(p, Class::Word)
                && matches!(
                    doc.text(p),
                    b"for" | b"foreach" | b"if" | b"unless" | b"while" | b"until"
                )
            {
                return true;
            }
            previous = doc.sprevious_sibling(p);
        }
        let Some(parent) = doc.parent(base) else {
            return false;
        };
        if doc.isa(parent, Class::Statement) {
            if doc.class(parent) != Class::Statement {
                return false;
            }
            let Some(grandparent) = doc.parent(parent) else {
                return false;
            };
            if !doc.isa(grandparent, Class::StructureList) {
                return false;
            }
            base = grandparent;
        } else {
            base = parent;
        }
        if !doc.isa(base, Class::StructureList) {
            return false;
        }
    }
}

/// `_is_in_correct_position_in_a_condition_or_foreach_loop_collection`.
fn is_in_condition_or_foreach_collection(
    doc: &Doc,
    elem: Id,
    following: Option<Id>,
) -> Result<bool, Fatal> {
    let mut parent = doc.parent(elem);
    while let Some(p) = parent {
        if doc.isa(p, Class::StructureCondition) {
            return Ok(is_in_correct_position_in_condition(doc, elem, following));
        }
        if doc.isa(p, Class::StructureList)
            && let Some(statement) = doc.statement(p)
            && doc.isa(statement, Class::StatementCompound)
            && doc.compound_type(statement)? == Some("foreach")
        {
            return Ok(true);
        }
        if doc.isa(p, Class::StructureFor) {
            let Some(condition) = doc.schildren(p).get(1).copied() else {
                return Ok(false);
            };
            let mut cursor = elem;
            while cursor != condition {
                let Some(up) = doc.parent(cursor) else {
                    return Ok(false);
                };
                cursor = up;
            }
            return Ok(true);
        }
        parent = doc.parent(p);
    }
    Ok(false)
}

/// `_is_in_correct_position_in_a_structure_condition`. Its loop test
/// compares an address with the condition through PPI's overloaded `!=`,
/// which is always true: only the returns inside end it.
fn is_in_correct_position_in_condition(doc: &Doc, elem: Id, following: Option<Id>) -> bool {
    let mut level = elem;
    loop {
        let mut cursor = if level == elem {
            following
        } else {
            Some(level)
        };
        while let Some(c) = cursor {
            if is_comma(doc, Some(c)) {
                let mut after = doc.snext_sibling(c);
                while is_comma(doc, after) {
                    after = after.and_then(|a| doc.snext_sibling(a));
                }
                if after.is_some() {
                    return false;
                }
                break;
            }
            cursor = doc.snext_sibling(c);
        }
        let Some(statement) = doc.parent(level) else {
            return true;
        };
        if !doc.isa(statement, Class::Statement) {
            return true;
        }
        match doc.parent(statement) {
            Some(l)
                if doc.isa(l, Class::StructureList) || doc.isa(l, Class::StructureCondition) =>
            {
                level = l;
            }
            _ => return true,
        }
    }
}

/// `_scan_backwards_for_grep`.
fn scan_backwards_for_grep(doc: &Doc, elem: Id) -> bool {
    let assignment = precedence_of(b"=").unwrap_or(0);
    let mut current = Some(elem);
    while let Some(c) = current {
        let parent = doc.parent(c);
        let mut cursor = c;
        while let Some(previous) = doc.sprevious_sibling(cursor) {
            if doc.isa(previous, Class::Word) && doc.text(previous) == b"grep" {
                return true;
            }
            if doc.isa(previous, Class::Operator)
                && precedence_of(doc.text(previous)).is_some_and(|p| p >= assignment)
            {
                return false;
            }
            cursor = previous;
        }
        current = parent;
    }
    false
}

/// `ProhibitCaptureWithoutTest`.
fn prohibit_capture_without_test(settings: &Settings, critic: &CriticDoc, elem: Id) -> Vec<Found> {
    let doc = &critic.doc;
    let text = doc.text(elem);
    if !(text.len() == 2 && text[0] == b'$' && (b'1'..=b'9').contains(&text[1])) {
        return Vec::new();
    }
    if is_in_conditional_expression(doc, elem) || is_in_conditional_structure(settings, doc, elem) {
        return Vec::new();
    }
    found("Capture variable used outside conditional", elem)
}

/// `_is_in_conditional_expression`.
fn is_in_conditional_expression(doc: &Doc, elem: Id) -> bool {
    let mut previous = doc.sprevious_sibling(elem);
    while let Some(p) = previous {
        if doc.isa(p, Class::Operator)
            && matches!(doc.text(p), b"&&" | b"||" | b"?" | b"and" | b"or" | b"xor")
        {
            let mut before = doc.sprevious_sibling(p);
            while let Some(b) = before {
                if doc.isa(b, Class::RegexpMatch) || doc.isa(b, Class::RegexpSubstitute) {
                    return true;
                }
                before = doc.sprevious_sibling(b);
            }
            return false;
        }
        previous = doc.sprevious_sibling(p);
    }
    false
}

/// `_is_in_conditional_structure`.
fn is_in_conditional_structure(settings: &Settings, doc: &Doc, elem: Id) -> bool {
    let Some(statement) = doc.statement(elem) else {
        return false;
    };
    let mut previous = doc.sprevious_sibling(statement);
    while let Some(p) = previous {
        if doc.class(p).is_node()
            && let Some(regexp) = exposed_match_or_substitute(doc, p)
        {
            return is_control_transfer_to_left(settings, doc, regexp, elem)
                || is_control_transfer_to_right(settings, doc, regexp, elem);
        }
        previous = doc.sprevious_sibling(p);
    }
    let mut parent = doc.parent(statement);
    while let Some(p) = parent {
        if doc.isa(p, Class::StatementCompound) || doc.isa(p, Class::StatementWhen) {
            return true;
        }
        if !doc.class(p).is_structure() {
            break;
        }
        if is_in_conditional_expression(doc, p) || is_in_conditional_structure(settings, doc, p) {
            return true;
        }
        parent = doc.parent(p);
    }
    false
}

/// `_find_exposed_match_or_substitute`: the last match or substitution
/// under `elem` not inside a block.
fn exposed_match_or_substitute(doc: &Doc, elem: Id) -> Option<Id> {
    let regexps = doc.find(elem, |d, e| {
        Some(d.isa(e, Class::RegexpSubstitute) || d.isa(e, Class::RegexpMatch))
    });
    'regexps: for &regexp in regexps.iter().rev() {
        let mut parent = doc.parent(regexp);
        while let Some(p) = parent {
            if p == elem {
                return Some(regexp);
            }
            if doc.isa(p, Class::StructureBlock) {
                continue 'regexps;
            }
            parent = doc.parent(p);
        }
    }
    None
}

/// `_is_control_transfer_to_left`.
fn is_control_transfer_to_left(settings: &Settings, doc: &Doc, regexp: Id, elem: Id) -> bool {
    let mut previous = doc.sprevious_sibling(regexp);
    let unless = loop {
        let Some(p) = previous else {
            return false;
        };
        if doc.isa(p, Class::Word) && doc.text(p) == b"unless" {
            break p;
        }
        previous = doc.sprevious_sibling(p);
    };
    let Some(first) = doc.parent(unless).and_then(|parent| doc.schild(parent, 0)) else {
        return false;
    };
    is_control_transfer(settings, doc, first, elem)
}

/// `_is_control_transfer_to_right`.
fn is_control_transfer_to_right(settings: &Settings, doc: &Doc, regexp: Id, elem: Id) -> bool {
    let Some(operator) = doc.snext_sibling(regexp) else {
        return false;
    };
    if !matches!(doc.content(operator).as_slice(), b"or" | b"||") {
        return false;
    }
    let Some(next) = doc.snext_sibling(operator) else {
        return false;
    };
    is_control_transfer(settings, doc, next, elem)
}

/// The shared end of `_is_control_transfer_to_left` and `_right`.
fn is_control_transfer(settings: &Settings, doc: &Doc, first: Id, elem: Id) -> bool {
    if let Some(method) = method_name(doc, first) {
        return settings.harsh.exception_sources.contains(doc.text(method));
    }
    settings
        .harsh
        .exception_sources
        .contains(&doc.content(first))
        || unambiguous_control_transfer(doc, first, elem)
}

/// `_get_method_name`.
fn method_name(doc: &Doc, elem: Id) -> Option<Id> {
    let text = doc.text(elem);
    let candidate = (doc.isa(elem, Class::Symbol) && text.first() == Some(&b'$'))
        || (doc.isa(elem, Class::Word)
            && !text.is_empty()
            && text.iter().all(|&c| super::ppi::is_word(c) || c == b':'));
    if !candidate {
        return None;
    }
    let mut prior = None;
    let mut next = doc.snext_sibling(elem)?;
    while doc.isa(next, Class::Operator) && doc.text(next) == b"->" {
        prior = Some(next);
        next = doc.snext_sibling(next)?;
    }
    prior?;
    doc.isa(next, Class::Word).then_some(next)
}

/// `_unambiguous_control_transfer`.
fn unambiguous_control_transfer(doc: &Doc, transfer: Id, elem: Id) -> bool {
    match doc.content(transfer).as_slice() {
        b"next" | b"last" | b"redo" | b"return" => true,
        b"goto" => unambiguous_goto(doc, transfer, elem),
        _ => false,
    }
}

/// `_unambiguous_goto`.
fn unambiguous_goto(doc: &Doc, transfer: Id, elem: Id) -> bool {
    let Some(target) = doc.snext_sibling(transfer) else {
        return false;
    };
    if doc.isa(target, Class::Symbol) && doc.text(target).first() == Some(&b'&') {
        return true;
    }
    if !doc.isa(target, Class::Word) {
        return false;
    }
    let mut container = target;
    while let Some(parent) = doc.parent(container) {
        container = parent;
        if doc.isa(container, Class::StructureBlock) {
            break;
        }
    }
    let name = doc.text(target);
    let Some(start) = doc.location(transfer) else {
        return false;
    };
    let end = doc.location(elem);
    let position = |l: &super::ppi::Location| (l.line, l.character);
    for label in doc.find(container, |d, e| Some(d.isa(e, Class::Label))) {
        // `\A $name \s* : \z`.
        let content = doc.text(label);
        let names_it = content.strip_prefix(name).is_some_and(|rest| {
            let rest = &rest[rest
                .iter()
                .take_while(|&&c| super::ppi::is_space(c))
                .count()..];
            rest == b":"
        });
        if !names_it {
            continue;
        }
        let Some(at) = doc.location(label) else {
            return false;
        };
        if position(&at) < position(&start) {
            return true;
        }
        return end.is_none_or(|e| position(&at) > position(&e));
    }
    true
}

/// The parameters of the policies of severity 3.
#[derive(Clone, Debug, Default)]
pub struct Harsh {
    /// The settings of the policies that read regular expressions.
    pub regexps: super::regexps::Regexps,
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
    pub exception_sources: HashSet<Vec<u8>>,
}

/// `ProhibitManyArgs`'s parameters.
#[derive(Clone, Debug, Default)]
pub struct ManyArgs {
    pub max_arguments: usize,
    pub skip_object: bool,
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

/// `short_name` for the policies of severity 3.
pub const fn short_name(policy: Policy) -> &'static str {
    match policy {
        Policy::ProhibitImplicitNewlines => "ValuesAndExpressions::ProhibitImplicitNewlines",
        Policy::ProhibitFormats => "Miscellanea::ProhibitFormats",
        Policy::ProhibitUniversalCan => "BuiltinFunctions::ProhibitUniversalCan",
        Policy::ProhibitUniversalIsa => "BuiltinFunctions::ProhibitUniversalIsa",
        Policy::ProhibitVoidGrep => "BuiltinFunctions::ProhibitVoidGrep",
        Policy::ProhibitVoidMap => "BuiltinFunctions::ProhibitVoidMap",
        Policy::ProhibitAutoloading => "ClassHierarchies::ProhibitAutoloading",
        Policy::ProhibitExplicitIsa => "ClassHierarchies::ProhibitExplicitISA",
        Policy::ProtectPrivateVars => "Variables::ProtectPrivateVars",
        Policy::RequireQuotedHeredocTerminator => {
            "ValuesAndExpressions::RequireQuotedHeredocTerminator"
        }
        Policy::ProhibitJoinedReadline => "InputOutput::ProhibitJoinedReadline",
        Policy::ProhibitUnrestrictedNoCritic => "Miscellanea::ProhibitUnrestrictedNoCritic",
        Policy::ProhibitSpecialLiteralHeredocTerminator => {
            "ValuesAndExpressions::ProhibitSpecialLiteralHeredocTerminator"
        }
        Policy::RequireInitializationForLocalVars => "Variables::RequireInitializationForLocalVars",
        Policy::ProhibitVersionStrings => "ValuesAndExpressions::ProhibitVersionStrings",
        Policy::RequireCheckedOpen => "InputOutput::RequireCheckedOpen",
        Policy::RequireSimpleSortBlock => "BuiltinFunctions::RequireSimpleSortBlock",
        Policy::ProhibitBacktickOperators => "InputOutput::ProhibitBacktickOperators",
        Policy::ProhibitLvalueSubstr => "BuiltinFunctions::ProhibitLvalueSubstr",
        Policy::ProhibitShiftRef => "BuiltinFunctions::ProhibitShiftRef",
        Policy::ProhibitExcessMainComplexity => "Modules::ProhibitExcessMainComplexity",
        Policy::ProhibitExcessComplexity => "Subroutines::ProhibitExcessComplexity",
        Policy::ProhibitCascadingIfElse => "ControlStructures::ProhibitCascadingIfElse",
        Policy::ProhibitDeepNests => "ControlStructures::ProhibitDeepNests",
        Policy::ProhibitComplexMappings => "BuiltinFunctions::ProhibitComplexMappings",
        Policy::ProhibitHardTabs => "CodeLayout::ProhibitHardTabs",
        Policy::ProhibitReusedNames => "Variables::ProhibitReusedNames",
        Policy::RequireTestLabels => "TestingAndDebugging::RequireTestLabels",
        Policy::ProhibitConditionalUseStatements => "Modules::ProhibitConditionalUseStatements",
        Policy::ProhibitAmbiguousNames => "NamingConventions::ProhibitAmbiguousNames",
        Policy::ProhibitPackageVars => "Variables::ProhibitPackageVars",
        Policy::ProhibitNegativeExpressionsInUnlessAndUntilConditions => {
            "ControlStructures::ProhibitNegativeExpressionsInUnlessAndUntilConditions"
        }
        Policy::ProhibitManyArgs => "Subroutines::ProhibitManyArgs",
        Policy::ProhibitMismatchedOperators => "ValuesAndExpressions::ProhibitMismatchedOperators",
        Policy::ProhibitComplexVersion => "ValuesAndExpressions::ProhibitComplexVersion",
        Policy::ProtectPrivateSubs => "Subroutines::ProtectPrivateSubs",
        Policy::ProhibitQuotesAsQuotelikeOperatorDelimiters => {
            "ValuesAndExpressions::ProhibitQuotesAsQuotelikeOperatorDelimiters"
        }
        Policy::RequireCarping => "ErrorHandling::RequireCarping",
        Policy::RequireCheckingReturnValueOfEval => {
            "ErrorHandling::RequireCheckingReturnValueOfEval"
        }
        Policy::ProhibitCaptureWithoutTest => "RegularExpressions::ProhibitCaptureWithoutTest",
        _ => "",
    }
}

/// `applies_to` for the policies of severity 3 (the first class, where a
/// policy names several: `elements` adds the others).
pub const fn applies_to(policy: Policy) -> Class {
    match policy {
        Policy::ProhibitImplicitNewlines => Class::Quote,
        Policy::ProhibitAutoloading
        | Policy::ProhibitExcessComplexity
        | Policy::ProhibitManyArgs
        | Policy::ProhibitAmbiguousNames => Class::StatementSub,
        Policy::ProhibitConditionalUseStatements | Policy::ProhibitVersionStrings => {
            Class::StatementInclude
        }
        Policy::ProhibitMismatchedOperators => Class::Operator,
        Policy::ProhibitCaptureWithoutTest => Class::Magic,
        Policy::ProhibitComplexVersion
        | Policy::ProhibitPackageVars
        | Policy::ProhibitExplicitIsa
        | Policy::ProtectPrivateVars => Class::Symbol,
        Policy::ProhibitQuotesAsQuotelikeOperatorDelimiters => Class::QuoteInterpolate,
        Policy::ProhibitExcessMainComplexity | Policy::ProhibitUnrestrictedNoCritic => {
            Class::Document
        }
        Policy::ProhibitCascadingIfElse | Policy::ProhibitDeepNests => Class::StatementCompound,
        Policy::ProhibitHardTabs => Class::Token,
        Policy::ProhibitReusedNames | Policy::RequireInitializationForLocalVars => {
            Class::StatementVariable
        }
        Policy::RequireQuotedHeredocTerminator
        | Policy::ProhibitSpecialLiteralHeredocTerminator => Class::HereDoc,
        Policy::ProhibitBacktickOperators => Class::QuoteLikeBacktick,
        _ => Class::Word,
    }
}

/// `$EXPL` of the policies of severity 3.
pub const fn explanation(policy: Policy) -> Explanation {
    match policy {
        Policy::ProhibitImplicitNewlines => Explanation::Pages(&[60, 61]),
        Policy::ProhibitFormats => Explanation::Pages(&[449]),
        Policy::ProhibitUniversalCan => Explanation::Text("Use eval{$obj->can($pkg)} instead"),
        Policy::ProhibitUniversalIsa => Explanation::Text("Use eval{$obj->isa($pkg)} instead"),
        Policy::ProhibitVoidGrep | Policy::ProhibitVoidMap => {
            Explanation::Text("Use a \"for\" loop instead")
        }
        Policy::ProhibitAutoloading => Explanation::Pages(&[393]),
        Policy::ProhibitExplicitIsa => Explanation::Pages(&[360]),
        Policy::ProtectPrivateVars | Policy::ProtectPrivateSubs => {
            Explanation::Text("Use published APIs")
        }
        Policy::RequireQuotedHeredocTerminator => Explanation::Pages(&[64]),
        Policy::ProhibitJoinedReadline => Explanation::Pages(&[213]),
        Policy::ProhibitUnrestrictedNoCritic => {
            Explanation::Text("Only disable the Policies you really need to disable")
        }
        Policy::RequireInitializationForLocalVars => Explanation::Pages(&[78]),
        Policy::ProhibitVersionStrings => Explanation::Text("Use a real number instead"),
        Policy::RequireCheckedOpen => {
            Explanation::Text("Check the return value of \"open\" for success")
        }
        Policy::RequireSimpleSortBlock => Explanation::Pages(&[149]),
        Policy::ProhibitBacktickOperators => Explanation::Text("Use IPC::Open3 instead"),
        Policy::ProhibitLvalueSubstr | Policy::ProhibitShiftRef => Explanation::Pages(&[165]),
        Policy::ProhibitExcessMainComplexity
        | Policy::ProhibitExcessComplexity
        | Policy::ProhibitDeepNests => Explanation::Text("Consider refactoring"),
        Policy::ProhibitCascadingIfElse => Explanation::Pages(&[117, 118]),
        Policy::ProhibitComplexMappings => Explanation::Pages(&[113]),
        Policy::ProhibitHardTabs => Explanation::Pages(&[20]),
        Policy::ProhibitReusedNames => Explanation::Text("Invent unique variable names"),
        Policy::RequireTestLabels => {
            Explanation::Text("Add a label argument to all Test::More functions")
        }
        Policy::ProhibitConditionalUseStatements => {
            Explanation::Text("Use \"require\" to conditionally include a module.")
        }
        Policy::ProhibitAmbiguousNames => Explanation::Pages(&[48]),
        Policy::ProhibitPackageVars => Explanation::Pages(&[73, 75]),
        Policy::ProhibitNegativeExpressionsInUnlessAndUntilConditions => Explanation::Pages(&[99]),
        Policy::ProhibitManyArgs => Explanation::Pages(&[182]),
        Policy::ProhibitMismatchedOperators => {
            Explanation::Text("Numeric/string operators and operands should match")
        }
        Policy::ProhibitComplexVersion => Explanation::Text(
            "If the version comes from outside the module, you can get everything from unexpected version changes to denial-of-service attacks.",
        ),
        Policy::ProhibitQuotesAsQuotelikeOperatorDelimiters => {
            Explanation::Text("Using quotes as delimiters for quote-like operators obfuscates code")
        }
        Policy::RequireCarping => Explanation::Pages(&[283]),
        Policy::ProhibitCaptureWithoutTest => Explanation::Pages(&[253]),
        Policy::RequireCheckingReturnValueOfEval => Explanation::Text(
            "You can't depend upon the value of $@/$EVAL_ERROR to tell whether an eval failed.",
        ),
        // `ProhibitSpecialLiteralHeredocTerminator`'s violations carry their
        // own.
        _ => Explanation::Text(""),
    }
}

/// `supported_parameters` of the policies of severity 3.
pub const fn parameters(policy: Policy) -> &'static [&'static str] {
    match policy {
        Policy::RequireCheckedOpen => &["autodie_modules"],
        Policy::ProhibitBacktickOperators => &["only_in_void_context"],
        Policy::ProhibitExcessMainComplexity | Policy::ProhibitExcessComplexity => &["max_mccabe"],
        Policy::ProhibitCascadingIfElse => &["max_elsif"],
        Policy::ProhibitDeepNests => &["max_nests"],
        Policy::ProhibitComplexMappings => &["max_statements"],
        Policy::ProhibitHardTabs => &["allow_leading_tabs"],
        Policy::ProhibitReusedNames => &["allow"],
        Policy::RequireTestLabels => &["modules"],
        Policy::ProhibitAmbiguousNames => &["forbid"],
        Policy::ProhibitPackageVars => &["packages", "add_packages"],
        Policy::ProhibitManyArgs => &["max_arguments", "skip_object"],
        Policy::ProhibitComplexVersion => &["forbid_use_version"],
        Policy::ProhibitCaptureWithoutTest => &["exception_source"],
        Policy::ProtectPrivateSubs => &["private_name_regex", "allow"],
        Policy::ProhibitQuotesAsQuotelikeOperatorDelimiters => &[
            "single_quote_allowed_operators",
            "double_quote_allowed_operators",
            "back_quote_allowed_operators",
        ],
        Policy::RequireCarping => &[
            "allow_messages_ending_with_newlines",
            "allow_in_main_unless_in_subroutine",
        ],
        _ => &[],
    }
}
