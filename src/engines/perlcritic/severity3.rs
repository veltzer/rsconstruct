//! The ported policies of severity 3, each from its module in
//! `Perl::Critic` 1.156.

use std::collections::HashSet;

use super::document::CriticDoc;
use super::policies::{Found, Policy, Settings, found, our_variables};
use super::ppi::version::Version;
use super::ppi::{Class, DOCUMENT, Doc, Id};
use super::utils::{
    Arg, Fatal, Node, first_arg, is_function_call, is_hash_key, parse_arg_list, precedence_of,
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
        let rest = &rest[rest.iter().take_while(|&&c| super::ppi::is_space(c)).count()..];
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
            let rest = &rest[rest.iter().take_while(|&&c| super::ppi::is_space(c)).count()..];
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
        if nodes
            .iter()
            .any(|n| n.isa(doc, Class::QuoteLikeReadline))
        {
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
        .find_first(elem, |d, e| Some(d.isa(e, Class::Operator) && d.text(e) == b"="))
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
        || !is_unchecked_call(critic, elem, &settings.autodie_modules)?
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
    arg.first()?.ok_or_else(|| "Can't call method \"isa\" on an undefined value".to_string())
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

/// The builtins an autodie argument makes fatal.
fn autodie_builtins(argument: &[u8]) -> &'static [&'static str] {
    const IO: &[&str] = &[
        "accept", "bind", "binmode", "chdir", "chmod", "close", "closedir", "connect", "dbmclose",
        "dbmopen", "fcntl", "fileno", "flock", "getsockopt", "ioctl", "link", "listen", "mkdir",
        "msgctl", "msgget", "msgrcv", "msgsnd", "open", "opendir", "pipe", "read", "readlink",
        "recv", "rename", "rmdir", "seek", "semctl", "semget", "semop", "send", "setsockopt",
        "shmctl", "shmget", "shmread", "shutdown", "socketpair", "symlink", "sysopen", "sysread",
        "sysseek", "syswrite", "truncate", "umask", "unlink",
    ];
    const DEFAULT: &[&str] = &[
        "accept", "bind", "binmode", "chdir", "chmod", "close", "closedir", "connect", "dbmclose",
        "dbmopen", "fcntl", "fileno", "flock", "fork", "getsockopt", "ioctl", "link", "listen",
        "mkdir", "msgctl", "msgget", "msgrcv", "msgsnd", "open", "opendir", "pipe", "read",
        "readlink", "recv", "rename", "rmdir", "seek", "semctl", "semget", "semop", "send",
        "setsockopt", "shmctl", "shmget", "shmread", "shutdown", "socketpair", "symlink",
        "sysopen", "sysread", "sysseek", "syswrite", "truncate", "umask", "unlink",
    ];
    const ALL: &[&str] = &[
        "accept", "bind", "binmode", "chdir", "chmod", "close", "closedir", "connect", "dbmclose",
        "dbmopen", "exec", "fcntl", "fileno", "flock", "fork", "getsockopt", "ioctl", "link",
        "listen", "mkdir", "msgctl", "msgget", "msgrcv", "msgsnd", "open", "opendir", "pipe",
        "read", "readlink", "recv", "rename", "rmdir", "seek", "semctl", "semget", "semop", "send",
        "setsockopt", "shmctl", "shmget", "shmread", "shutdown", "socketpair", "symlink",
        "sysopen", "sysread", "sysseek", "system", "syswrite", "truncate", "umask", "unlink",
    ];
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
            "accept", "bind", "connect", "getsockopt", "listen", "recv", "send", "setsockopt",
            "shutdown", "socketpair",
        ],
        b":io" => IO,
        b":default" => DEFAULT,
        b":all" => ALL,
        // Each builtin maps to itself.
        other => ALL
            .iter()
            .find(|b| b.as_bytes() == other)
            .map_or(&[], std::slice::from_ref),
    }
}

/// `_is_covered_by_autodie`.
fn is_covered_by_autodie(doc: &Doc, elem: Id, include: Id) -> Result<bool, Fatal> {
    let name = doc.text(elem);
    let covers = |argument: &[u8]| autodie_builtins(argument).iter().any(|b| b.as_bytes() == name);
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
        let node = arg.first()?.ok_or_else(|| {
            "Can't call method \"string\" on an undefined value".to_string()
        })?;
        if !node.isa(doc, Class::Quote) {
            return Err(format!(
                "Can't locate object method \"string\" via package \"{}\"",
                node.elem().map_or("PPI::Token::Quote::Single", |id| doc.class(id).name())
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
    if !settings.only_in_void_context {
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
    if score <= settings.max_mccabe {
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
    if score <= settings.max_mccabe {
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
    if elsifs <= settings.max_elsif {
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
    if nests <= settings.max_nests {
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
    if settings.max_statements >= statements.len()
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
    if settings.allow_leading_tabs {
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
        .filter(|n| !settings.reused_allow.contains(n))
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
