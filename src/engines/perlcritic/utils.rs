//! The parts of `Perl::Critic::Utils` the ported policies call.

use super::ppi::{Class, Doc, Id, perl_substr, split_whitespace};

/// An element of an argument list: a tree element, or one of the
/// `PPI::Token::Quote::Single` tokens `split_nodes_on_comma` makes of a
/// `qw()` list's words (which are not in the tree).
#[derive(Clone, Debug)]
pub enum Node {
    Elem(Id),
    QwWord { content: Vec<u8> },
}

impl Node {
    pub fn content(&self, doc: &Doc) -> Vec<u8> {
        match self {
            Self::Elem(id) => doc.content(*id),
            Self::QwWord { content, .. } => content.clone(),
        }
    }

    pub fn isa(&self, doc: &Doc, class: Class) -> bool {
        match self {
            Self::Elem(id) => doc.isa(*id, class),
            Self::QwWord { .. } => Class::QuoteSingle.isa(class),
        }
    }

    /// `string`, for a Quote.
    pub fn string(&self, doc: &Doc) -> Vec<u8> {
        match self {
            Self::Elem(id) => doc.quote_string(*id),
            Self::QwWord { content, .. } => perl_substr(
                content,
                1,
                Some(crate::numeric::to_isize(content.len()) - 2),
            ),
        }
    }

    pub const fn elem(&self) -> Option<Id> {
        match self {
            Self::Elem(id) => Some(*id),
            Self::QwWord { .. } => None,
        }
    }
}

/// One argument from `parse_arg_list`: a list of nodes (an array
/// reference in Perl, `None` for a hole the comma splitting leaves), or a
/// statement that is not an expression, which Perl returns bare.
#[derive(Clone, Debug)]
pub enum Arg {
    Nodes(Option<Vec<Node>>),
    Elem(Id),
}

/// What a policy does with an argument that Perl would die on.
pub type Fatal = String;

impl Arg {
    /// `$arg->[0]`: Perl dies on a bare element ("Not an ARRAY
    /// reference"), and a hole autovivifies to undef.
    pub fn first(&self) -> Result<Option<&Node>, Fatal> {
        match self {
            Self::Nodes(Some(nodes)) => Ok(nodes.first()),
            Self::Nodes(None) => Ok(None),
            Self::Elem(_) => Err("Not an ARRAY reference".to_string()),
        }
    }

    /// `$arg->[1]`.
    pub fn second(&self) -> Result<Option<&Node>, Fatal> {
        match self {
            Self::Nodes(Some(nodes)) => Ok(nodes.get(1)),
            Self::Nodes(None) => Ok(None),
            Self::Elem(_) => Err("Not an ARRAY reference".to_string()),
        }
    }

    /// Whether Perl sees the argument as true (a hole is undef).
    pub const fn defined(&self) -> bool {
        !matches!(self, Self::Nodes(None))
    }
}

/// `%PRECEDENCE_OF`.
pub const fn precedence_of(op: &[u8]) -> Option<u32> {
    Some(match op {
        b"->" => 1,
        b"++" | b"--" => 2,
        b"**" => 3,
        b"!" | b"~" | b"\\" => 4,
        b"=~" | b"!~" => 5,
        b"*" | b"/" | b"%" | b"x" => 6,
        b"+" | b"-" | b"." => 7,
        b"<<" | b">>" => 8,
        b"-R" | b"-W" | b"-X" | b"-r" | b"-w" | b"-x" | b"-e" | b"-O" | b"-o" | b"-z" | b"-s"
        | b"-M" | b"-A" | b"-C" | b"-S" | b"-c" | b"-b" | b"-f" | b"-d" | b"-p" | b"-l" | b"-u"
        | b"-g" | b"-k" | b"-t" | b"-T" | b"-B" => 9,
        b"<" | b">" | b"<=" | b">=" | b"lt" | b"gt" | b"le" | b"ge" => 10,
        b"==" | b"!=" | b"<=>" | b"eq" | b"ne" | b"cmp" | b"~~" => 11,
        b"&" => 12,
        b"|" | b"^" => 13,
        b"&&" => 14,
        b"//" | b"||" => 15,
        b".." => 16,
        b"..." => 17,
        b"?" | b":" => 18,
        b"=" | b"+=" | b"-=" | b"*=" | b"/=" | b"%=" | b"||=" | b"&&=" | b"|=" | b"&=" | b"**="
        | b"x=" | b".=" | b"^=" | b"<<=" | b">>=" | b"//=" => 19,
        b"," | b"=>" => 20,
        b"not" => 22,
        b"and" => 23,
        b"or" | b"xor" => 24,
        _ => return None,
    })
}

/// `@B::Keywords::Functions` (`B::Keywords` 1.29), sorted bytewise.
const PERL_BUILTINS: &[&str] = &[
    "-A",
    "-B",
    "-C",
    "-M",
    "-O",
    "-R",
    "-S",
    "-T",
    "-W",
    "-X",
    "-b",
    "-c",
    "-d",
    "-e",
    "-f",
    "-g",
    "-k",
    "-l",
    "-o",
    "-p",
    "-r",
    "-s",
    "-t",
    "-u",
    "-w",
    "-x",
    "-z",
    "AUTOLOAD",
    "BEGIN",
    "CHECK",
    "DESTROY",
    "END",
    "INIT",
    "UNITCHECK",
    "__SUB__",
    "abs",
    "accept",
    "alarm",
    "atan2",
    "bind",
    "binmode",
    "bless",
    "break",
    "caller",
    "chdir",
    "chmod",
    "chomp",
    "chop",
    "chown",
    "chr",
    "chroot",
    "close",
    "closedir",
    "connect",
    "cos",
    "crypt",
    "dbmclose",
    "dbmopen",
    "defined",
    "delete",
    "die",
    "dump",
    "each",
    "endgrent",
    "endhostent",
    "endnetent",
    "endprotoent",
    "endpwent",
    "endservent",
    "eof",
    "eval",
    "evalbytes",
    "exec",
    "exists",
    "exit",
    "exp",
    "fc",
    "fcntl",
    "fileno",
    "flock",
    "fork",
    "format",
    "formline",
    "getc",
    "getgrent",
    "getgrgid",
    "getgrnam",
    "gethostbyaddr",
    "gethostbyname",
    "gethostent",
    "getlogin",
    "getnetbyaddr",
    "getnetbyname",
    "getnetent",
    "getpeername",
    "getpgrp",
    "getppid",
    "getpriority",
    "getprotobyname",
    "getprotobynumber",
    "getprotoent",
    "getpwent",
    "getpwnam",
    "getpwuid",
    "getservbyname",
    "getservbyport",
    "getservent",
    "getsockname",
    "getsockopt",
    "given",
    "glob",
    "gmtime",
    "goto",
    "grep",
    "hex",
    "index",
    "int",
    "ioctl",
    "isa",
    "join",
    "keys",
    "kill",
    "last",
    "lc",
    "lcfirst",
    "length",
    "link",
    "listen",
    "local",
    "localtime",
    "lock",
    "log",
    "lstat",
    "map",
    "mkdir",
    "msgctl",
    "msgget",
    "msgrcv",
    "msgsnd",
    "my",
    "next",
    "not",
    "oct",
    "open",
    "opendir",
    "ord",
    "our",
    "pack",
    "pipe",
    "pop",
    "pos",
    "print",
    "printf",
    "prototype",
    "push",
    "quotemeta",
    "rand",
    "read",
    "readdir",
    "readline",
    "readlink",
    "readpipe",
    "recv",
    "redo",
    "ref",
    "rename",
    "require",
    "reset",
    "return",
    "reverse",
    "rewinddir",
    "rindex",
    "rmdir",
    "say",
    "scalar",
    "seek",
    "seekdir",
    "select",
    "semctl",
    "semget",
    "semop",
    "send",
    "setgrent",
    "sethostent",
    "setnetent",
    "setpgrp",
    "setpriority",
    "setprotoent",
    "setpwent",
    "setservent",
    "setsockopt",
    "shift",
    "shmctl",
    "shmget",
    "shmread",
    "shmwrite",
    "shutdown",
    "sin",
    "sleep",
    "socket",
    "socketpair",
    "sort",
    "splice",
    "split",
    "sprintf",
    "sqrt",
    "srand",
    "stat",
    "study",
    "substr",
    "symlink",
    "syscall",
    "sysopen",
    "sysread",
    "sysseek",
    "system",
    "syswrite",
    "tell",
    "telldir",
    "tie",
    "tied",
    "time",
    "times",
    "truncate",
    "uc",
    "ucfirst",
    "umask",
    "undef",
    "unlink",
    "unpack",
    "unshift",
    "untie",
    "use",
    "utime",
    "values",
    "vec",
    "wait",
    "waitpid",
    "wantarray",
    "warn",
    "when",
    "write",
];

/// `is_perl_builtin`.
pub fn is_perl_builtin(name: &[u8]) -> bool {
    PERL_BUILTINS
        .binary_search_by(|builtin| builtin.as_bytes().cmp(name))
        .is_ok()
}

/// `%GLOBALS`: the arrays, hashes, scalars and filehandles of
/// `B::Keywords` 1.29 without their sigils, and `\`, sorted bytewise.
const PERL_GLOBALS: &[&str] = &[
    "!",
    "\"",
    "#",
    "$",
    "%",
    "&",
    "'",
    "(",
    ")",
    "+",
    ",",
    "-",
    ".",
    "/",
    "0",
    ":",
    ";",
    "<",
    "=",
    ">",
    "?",
    "@",
    "ACCUMULATOR",
    "ARG",
    "ARGV",
    "ARGVOUT",
    "BASETIME",
    "CHILD_ERROR",
    "COMPILING",
    "CORE",
    "CORE::GLOBAL::",
    "DATA",
    "DEBUGGING",
    "EFFECTIVE_GROUP_ID",
    "EFFECTIVE_USER_ID",
    "EGID",
    "ENV",
    "ERRNO",
    "EUID",
    "EVAL_ERROR",
    "EXCEPTIONS_BEING_CAUGHT",
    "EXECUTABLE_NAME",
    "EXTENDED_OS_ERROR",
    "F",
    "FORMAT_FORMFEED",
    "FORMAT_LINES_LEFT",
    "FORMAT_LINES_PER_PAGE",
    "FORMAT_LINE_BREAK_CHARACTERS",
    "FORMAT_NAME",
    "FORMAT_PAGE_NUMBER",
    "FORMAT_TOP_NAME",
    "GID",
    "INC",
    "INPLACE_EDIT",
    "INPUT_LINE_NUMBER",
    "INPUT_RECORD_SEPARATOR",
    "LAST_MATCH_END",
    "LAST_MATCH_START",
    "LAST_PAREN_MATCH",
    "LAST_REGEXP_CODE_RESULT",
    "LAST_SUBMATCH_RESULT",
    "LIST_SEPARATOR",
    "MATCH",
    "NR",
    "OFMT",
    "OFS",
    "ORS",
    "OSNAME",
    "OS_ERROR",
    "OUTPUT_AUTOFLUSH",
    "OUTPUT_FIELD_SEPARATOR",
    "OUTPUT_RECORD_SEPARATOR",
    "OVERLOAD",
    "PERLDB",
    "PERL_VERSION",
    "PID",
    "POSTMATCH",
    "PREMATCH",
    "PROCESS_ID",
    "PROGRAM_NAME",
    "REAL_GROUP_ID",
    "REAL_USER_ID",
    "RS",
    "SIG",
    "STDERR",
    "STDIN",
    "STDOUT",
    "SUBSCRIPT_SEPARATOR",
    "SUBSEP",
    "SYSTEM_FD_MAX",
    "UID",
    "WARNING",
    "[",
    "\\",
    "]",
    "^",
    "^A",
    "^C",
    "^CHILD_ERROR_NATIVE",
    "^D",
    "^E",
    "^ENCODING",
    "^F",
    "^GLOBAL_PHASE",
    "^H",
    "^I",
    "^L",
    "^LAST_FH",
    "^M",
    "^MATCH",
    "^N",
    "^O",
    "^OPEN",
    "^P",
    "^POSTMATCH",
    "^PREMATCH",
    "^R",
    "^RE_DEBUG_FLAGS",
    "^RE_TRIE_MAXBUF",
    "^S",
    "^T",
    "^TAINT",
    "^UNICODE",
    "^UTF8CACHE",
    "^UTF8LOCALE",
    "^V",
    "^W",
    "^WARNING_BITS",
    "^WIDE_SYSTEM_CALLS",
    "^WIN32_SLOPPY_STAT",
    "^X",
    "_",
    "`",
    "a",
    "b",
    "main",
    "|",
    "~",
];

/// `is_perl_global`, for a symbol's content.
pub fn is_perl_global(content: &[u8]) -> bool {
    let name = match content.first() {
        Some(b'$' | b'@' | b'%' | b'*') => &content[1..],
        _ => content,
    };
    PERL_GLOBALS
        .binary_search_by(|global| global.as_bytes().cmp(name))
        .is_ok()
}

/// `%BUILTINS_WHICH_TAKE_MULTIPLE_ARGUMENTS`, those which provide list
/// context included, sorted bytewise.
const MULTIPLE_ARGUMENT_BUILTINS: &[&str] = &[
    "accept",
    "atan2",
    "bind",
    "binmode",
    "bless",
    "chmod",
    "chown",
    "connect",
    "crypt",
    "dbmopen",
    "die",
    "exec",
    "fcntl",
    "flock",
    "formline",
    "gethostbyaddr",
    "getnetbyaddr",
    "getpriority",
    "getservbyname",
    "getservbyport",
    "getsockopt",
    "grep",
    "import",
    "index",
    "ioctl",
    "join",
    "kill",
    "link",
    "listen",
    "map",
    "mkdir",
    "msgctl",
    "msgget",
    "msgrcv",
    "msgsnd",
    "no",
    "open",
    "opendir",
    "pack",
    "pipe",
    "print",
    "printf",
    "push",
    "read",
    "recv",
    "rename",
    "reverse",
    "rindex",
    "say",
    "seek",
    "seekdir",
    "select",
    "semctl",
    "semget",
    "semop",
    "send",
    "setpgrp",
    "setpriority",
    "setsockopt",
    "shmctl",
    "shmget",
    "shmread",
    "shmwrite",
    "shutdown",
    "socket",
    "socketpair",
    "sort",
    "splice",
    "split",
    "sprintf",
    "substr",
    "symlink",
    "syscall",
    "sysopen",
    "sysread",
    "sysseek",
    "system",
    "syswrite",
    "tie",
    "truncate",
    "unlink",
    "unpack",
    "unshift",
    "use",
    "utime",
    "vec",
    "waitpid",
    "warn",
];

/// `%BUILTINS_WHICH_TAKE_ONE_ARGUMENT` and `%BUILTINS_WHICH_TAKE_NO_ARGUMENTS`,
/// sorted bytewise.
const ONE_OR_NO_ARGUMENT_BUILTINS: &[&str] = &[
    "closedir",
    "dbmclose",
    "delete",
    "each",
    "endgrent",
    "endhostent",
    "endnetent",
    "endprotoent",
    "endpwent",
    "endservent",
    "exists",
    "fileno",
    "fork",
    "format",
    "getgrent",
    "getgrgid",
    "getgrnam",
    "gethostbyname",
    "gethostent",
    "getlogin",
    "getnetbyname",
    "getnetent",
    "getpeername",
    "getpgrp",
    "getppid",
    "getprotobyname",
    "getprotobynumber",
    "getprotoent",
    "getpwent",
    "getpwnam",
    "getpwuid",
    "getservent",
    "getsockname",
    "goto",
    "keys",
    "local",
    "prototype",
    "readdir",
    "readline",
    "readpipe",
    "rewinddir",
    "scalar",
    "setgrent",
    "sethostent",
    "setnetent",
    "setprotoent",
    "setpwent",
    "setservent",
    "split",
    "telldir",
    "tied",
    "time",
    "times",
    "untie",
    "values",
    "wait",
    "wantarray",
];

fn in_table(table: &[&str], name: &[u8]) -> bool {
    table
        .binary_search_by(|entry| entry.as_bytes().cmp(name))
        .is_ok()
}

/// `is_perl_builtin_with_multiple_arguments`.
pub fn is_perl_builtin_with_multiple_arguments(name: &[u8]) -> bool {
    in_table(MULTIPLE_ARGUMENT_BUILTINS, name)
}

/// `is_perl_builtin_with_zero_and_or_one_arguments`: one argument, none,
/// or an optional one (a builtin that does not take several).
pub fn is_perl_builtin_with_zero_and_or_one_arguments(name: &[u8]) -> bool {
    in_table(ONE_OR_NO_ARGUMENT_BUILTINS, name)
        || is_perl_builtin(name) && !is_perl_builtin_with_multiple_arguments(name)
}

/// `@B::Keywords::Barewords` and `BarewordsExtra`.
pub const fn is_perl_bareword(name: &[u8]) -> bool {
    matches!(
        name,
        b"__FILE__"
            | b"__LINE__"
            | b"__PACKAGE__"
            | b"__DATA__"
            | b"__END__"
            | b"NULL"
            | b"and"
            | b"cmp"
            | b"continue"
            | b"do"
            | b"else"
            | b"elsif"
            | b"eq"
            | b"for"
            | b"foreach"
            | b"ge"
            | b"gt"
            | b"if"
            | b"le"
            | b"lock"
            | b"lt"
            | b"m"
            | b"ne"
            | b"no"
            | b"or"
            | b"package"
            | b"q"
            | b"qq"
            | b"qr"
            | b"qw"
            | b"qx"
            | b"s"
            | b"sub"
            | b"tr"
            | b"unless"
            | b"until"
            | b"while"
            | b"x"
            | b"xor"
            | b"y"
            | b"break"
            | b"given"
            | b"when"
            | b"default"
            | b"state"
            | b"try"
            | b"catch"
            | b"defer"
            | b"finally"
            | b"ADJUST"
            | b"class"
            | b"field"
            | b"method"
            | b"__CLASS__"
            | b"import"
            | b"unimport"
    )
}

/// `@B::Keywords::Filehandles`.
const fn is_perl_filehandle(name: &[u8]) -> bool {
    matches!(
        name,
        b"*ARGV" | b"ARGV" | b"*_" | b"_" | b"ARGVOUT" | b"DATA" | b"STDIN" | b"STDOUT" | b"STDERR"
    )
}

/// `_name_for_sub_or_stringified_element`.
fn name_for(doc: &Doc, elem: Id) -> Vec<u8> {
    if doc.isa(elem, Class::StatementSub) {
        doc.sub_name(elem)
    } else {
        doc.content(elem)
    }
}

fn is_op(doc: &Doc, elem: Option<Id>, op: &[u8]) -> bool {
    elem.is_some_and(|e| doc.isa(e, Class::Operator) && doc.text(e) == op)
}

/// `is_hash_key`.
pub fn is_hash_key(doc: &Doc, elem: Id) -> bool {
    let sib = doc.snext_sibling(elem);
    if sib.is_some_and(|s| doc.isa(s, Class::StructureList)) {
        return false;
    }
    let Some(parent) = doc.parent(elem) else {
        return false;
    };
    let Some(grandparent) = doc.parent(parent) else {
        return false;
    };
    if doc.isa(grandparent, Class::StructureSubscript) {
        if sib.is_some() && !(is_op(doc, sib, b",") || is_op(doc, sib, b"=>")) {
            return false;
        }
        return true;
    }
    is_op(doc, sib, b"=>")
}

/// `is_included_module_name`.
pub fn is_included_module_name(doc: &Doc, elem: Id) -> bool {
    let Some(statement) = doc.statement(elem) else {
        return false;
    };
    doc.isa(statement, Class::StatementInclude) && doc.schild(statement, 1) == Some(elem)
}

/// `is_label_pointer`.
fn is_label_pointer(doc: &Doc, elem: Id) -> bool {
    let Some(statement) = doc.statement(elem) else {
        return false;
    };
    if !doc.isa(statement, Class::StatementBreak) {
        return false;
    }
    doc.sprevious_sibling(elem).is_some_and(|p| {
        matches!(
            doc.content(p).as_slice(),
            b"redo" | b"goto" | b"next" | b"last"
        )
    })
}

/// `is_method_call`.
pub fn is_method_call(doc: &Doc, elem: Id) -> bool {
    is_op(doc, doc.sprevious_sibling(elem), b"->")
}

/// `is_class_name`.
fn is_class_name(doc: &Doc, elem: Id) -> bool {
    is_op(doc, doc.snext_sibling(elem), b"->") && !is_op(doc, doc.sprevious_sibling(elem), b"->")
}

/// `is_package_declaration`.
fn is_package_declaration(doc: &Doc, elem: Id) -> bool {
    let Some(statement) = doc.statement(elem) else {
        return false;
    };
    doc.isa(statement, Class::StatementPackage) && doc.schild(statement, 1) == Some(elem)
}

/// `is_subroutine_name`.
pub fn is_subroutine_name(doc: &Doc, elem: Id) -> bool {
    let Some(sib) = doc.sprevious_sibling(elem) else {
        return false;
    };
    if !doc.is(sib, "sub") {
        return false;
    }
    doc.statement(elem)
        .is_some_and(|s| doc.isa(s, Class::StatementSub))
}

/// `is_function_call`.
pub fn is_function_call(doc: &Doc, elem: Id) -> bool {
    let name = name_for(doc, elem);
    !(is_perl_bareword(&name)
        || is_perl_filehandle(&name)
        || is_package_declaration(doc, elem)
        || is_included_module_name(doc, elem)
        || is_method_call(doc, elem)
        || is_class_name(doc, elem)
        || is_subroutine_name(doc, elem)
        || is_label_pointer(doc, elem)
        || is_hash_key(doc, elem))
}

/// `first_arg`.
pub fn first_arg(doc: &Doc, elem: Id) -> Option<Id> {
    let sib = doc.snext_sibling(elem)?;
    if doc.isa(sib, Class::StructureList) {
        let expr = doc.schild(sib, 0)?;
        return if doc.isa(expr, Class::Statement) {
            doc.schild(expr, 0)
        } else {
            Some(expr)
        };
    }
    Some(sib)
}

/// `is_ppi_expression_or_generic_statement`.
pub fn is_expression_or_generic_statement(doc: &Doc, elem: Id) -> bool {
    let class = doc.class(elem);
    class.isa(Class::StatementExpression) || class == Class::Statement
}

/// `parse_arg_list`.
pub fn parse_arg_list(doc: &Doc, elem: Id) -> Vec<Arg> {
    let Some(sib) = doc.snext_sibling(elem) else {
        return Vec::new();
    };
    if doc.isa(sib, Class::StructureList) {
        let mut out = Vec::new();
        for item in doc.schildren(sib) {
            if is_expression_or_generic_statement(doc, item) {
                let nodes: Vec<Node> = doc.schildren(item).into_iter().map(Node::Elem).collect();
                out.extend(split_nodes_on_comma(doc, &nodes));
            } else {
                out.push(Arg::Elem(item));
            }
        }
        return out;
    }
    let mut args = Vec::new();
    let mut iter = elem;
    while let Some(next) = doc.snext_sibling(iter) {
        iter = next;
        if doc.isa(next, Class::StructureToken) && doc.text(next) == b";" {
            break;
        }
        if doc.isa(next, Class::Operator) && precedence_of(doc.text(next)).is_some_and(|p| p >= 22)
        {
            break;
        }
        args.push(Node::Elem(next));
    }
    split_nodes_on_comma(doc, &args)
}

/// `split_nodes_on_comma`.
pub fn split_nodes_on_comma(doc: &Doc, nodes: &[Node]) -> Vec<Arg> {
    let mut i = 0;
    let mut stacks: Vec<Option<Vec<Node>>> = Vec::new();
    let push = |stacks: &mut Vec<Option<Vec<Node>>>, i: usize, node: Node| {
        while stacks.len() <= i {
            stacks.push(None);
        }
        stacks[i].get_or_insert_with(Vec::new).push(node);
    };
    for node in nodes {
        let content = node.content(doc);
        if node.isa(doc, Class::Operator) && (content == b"," || content == b"=>") {
            if !stacks.is_empty() {
                i += 1;
            }
            continue;
        }
        if let Node::Elem(id) = node
            && doc.isa(*id, Class::QuoteLikeWords)
        {
            let words = doc.elems[*id]
                .quote
                .as_ref()
                .and_then(|q| q.sections.first())
                .map(|s| {
                    perl_substr(
                        &content,
                        crate::numeric::to_isize(s.position),
                        Some(crate::numeric::to_isize(s.size)),
                    )
                })
                .unwrap_or_default();
            for word in split_whitespace(&words) {
                let mut quoted = vec![b'\''];
                quoted.extend(word);
                quoted.push(b'\'');
                push(&mut stacks, i, Node::QwWord { content: quoted });
                i += 1;
            }
            continue;
        }
        push(&mut stacks, i, node.clone());
    }
    stacks.into_iter().map(Arg::Nodes).collect()
}

/// `shebang_line`.
pub fn shebang_line(doc: &Doc) -> Option<Vec<u8>> {
    let first = *doc.children(super::ppi::DOCUMENT).first()?;
    if !doc.isa(first, Class::Comment) {
        return None;
    }
    let location = doc.location(first)?;
    if location.line != 1 || location.character != 1 {
        return None;
    }
    let content = doc.text(first);
    content.starts_with(b"#!").then(|| content.to_vec())
}
