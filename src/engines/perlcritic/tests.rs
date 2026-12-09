//! The port checked against PPI and `Perl::Critic` themselves: the Perl
//! files in `testdata/` (each `caseNNN.pl` also as a `.pm`, a module to
//! the policies that care) and mutated copies of them are parsed by both,
//! tree against tree with every token's location, and critiqued by both
//! under several profiles, report against report.
//!
//! `Perl::Critic` 1.156 and PPI 1.284, the versions ported, must be
//! installed (CI installs them with perlcritic): a missing or different
//! version fails these tests, it never skips them.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::document::CriticDoc;
use super::ppi::{Class, DOCUMENT, Doc, parse};
use super::ppix::regexp::{Class as RegexpClass, NodeId, Regexp};
use super::{Outcome, check_file, profile, regexps};

const PERL_CRITIC_VERSION: &str = "1.156";
const PPI_VERSION: &str = "1.284";

/// Mutated copies made of each fixture.
const MUTANTS_PER_FIXTURE: usize = 4;

/// The tree of each file, one element per line, as `dump_tree` prints it.
const DUMP_PL: &str = r#"
use strict; use warnings; use PPI;
sub esc { my $s = shift; my $o = "'"; for my $c (split //, $s) { my $n = ord $c;
  if ($c eq "\n") { $o .= "\\n" } elsif ($c eq "\t") { $o .= "\\t" } elsif ($c eq "\\") { $o .= "\\\\" }
  elsif ($c eq "'") { $o .= "\\'" } elsif ($n >= 0x20 && $n <= 0x7e) { $o .= $c } else { $o .= sprintf("\\x%02x", $n) } }
  return "$o'"; }
sub dump_el { my ($e, $d) = @_; my $in = "  " x $d;
  if ($e->isa('PPI::Token')) { my $l = $e->{_location}; my $loc = $l ? " \@$l->[0]:$l->[1]:$l->[3]" : "";
    print "$in", ref($e), " ", esc($e->{content}), "$loc\n"; return }
  print "$in", ref($e), "\n";
  if ($e->isa('PPI::Structure')) { dump_el($e->start, $d+1) if $e->start; }
  dump_el($_, $d+1) for @{$e->{children}};
  if ($e->isa('PPI::Structure')) { dump_el($e->finish, $d+1) if $e->finish; } }
for my $f (@ARGV) { print "== $f\n"; my $doc = PPI::Document->new($f);
  if (!$doc) { print "ERROR: ", PPI::Document::errstr(), "\n"; next }
  $doc->index_locations; print "PPI::Document\n"; dump_el($_, 1) for @{$doc->{children}}; }
"#;

/// Each string of each file as `PPIx::QuoteLike` parses it: whether it
/// interpolates, its failures, its tokens, and what each interpolation
/// hands to PPI.
const QUOTELIKE_PL: &str = r#"
use strict; use warnings; use PPI; use PPIx::QuoteLike; use PPIx::QuoteLike::Utils ();
sub esc { my $s = shift; my $o = "'"; for my $c (split //, $s) { my $n = ord $c;
  if ($c eq "\n") { $o .= "\\n" } elsif ($c eq "\t") { $o .= "\\t" } elsif ($c eq "\\") { $o .= "\\\\" }
  elsif ($c eq "'") { $o .= "\\'" } elsif ($n >= 0x20 && $n <= 0x7e) { $o .= $c } else { $o .= sprintf("\\x%02x", $n) } }
  return "$o'"; }
my @classes = qw(PPI::Token::Quote PPI::Token::QuoteLike::Backtick PPI::Token::QuoteLike::Command
  PPI::Token::QuoteLike::Readline PPI::Token::HereDoc);
for my $f (@ARGV) { print "== $f\n"; my $doc = PPI::Document->new($f) or next;
  my $strings = $doc->find(sub { my $e = $_[1]; for my $c (@classes) { return 1 if $e->isa($c) } 0 }) || [];
  for my $e (@$strings) {
    my $q = PPIx::QuoteLike->new($e);
    printf "%s interpolates=%d failures=%d\n", esc($e->content), ($q->interpolates ? 1 : 0), $q->failures;
    for my $t ($q->elements) { my ($c) = ref($t) =~ /::(\w+)\z/; print "  $c ", esc($t->content), "\n" }
    for my $t ($q->elements) { $t->isa('PPIx::QuoteLike::Token::Interpolation') or next;
      print "  ppi ", esc(PPIx::QuoteLike::Utils::__normalize_interpolation_for_ppi($t->content)), "\n" } } }
"#;

/// Each regular expression of each file as `Perl::Critic` hands it to
/// `PPIx::Regexp` (`ppix_regexp_from_element`, with the `use re` modifiers
/// in scope): its tree, failures, captures, modifiers, references and code.
const REGEXP_PL: &str = r#"
use strict; use warnings; use Perl::Critic::Document;
$SIG{__WARN__} = sub { };
sub esc { my ($s) = @_; return 'undef' unless defined $s;
  $s =~ s/([^\x20-\x7e]|\\)/sprintf '\\x%02X', ord $1/ge; return $s; }
my @MODS = qw{ i m s x xx g e r p n a aa u l d c o };
my @WILD = qw{ i m s x g e r p n c o a d l u };
sub attrs { my ($e) = @_; my $out = '';
  if ($e->isa('PPIx::Regexp::Structure::Capture')) { my $n = $e->number(); $out .= ' num=' . (defined $n ? $n + 0 : 'undef') }
  if ($e->isa('PPIx::Regexp::Structure::NamedCapture')) { my $n = eval { $e->name() }; $out .= " name='" . esc($n) . "'" }
  if ($e->isa('PPIx::Regexp::Token::Reference')) { my $abs = $e->absolute();
    $out .= ' named=' . ($e->is_named() ? 1 : 0) . " name='" . esc($e->name()) . "'"
      . ' abs=' . (defined $abs ? $abs + 0 : 'undef') . ' rel=' . ($e->is_relative() ? 1 : 0) }
  if ($e->isa('PPIx::Regexp::Token::Code')) { $out .= " ppi='" . esc($e->__ppi_normalize_content()) . "'" }
  return $out; }
sub walk { my ($e, $depth, $label) = @_; my $ind = '  ' x $depth; my $sig = $e->significant() ? 1 : 0;
  if ($e->isa('PPIx::Regexp::Node')) { print "$ind$label", ref $e, " sig=$sig", attrs($e), "\n";
    if ($e->isa('PPIx::Regexp::Structure')) {
      walk($_, $depth + 1, 'S ') for $e->start(); walk($_, $depth + 1, 'T ') for $e->type();
      walk($_, $depth + 1, 'C ') for $e->children(); walk($_, $depth + 1, 'F ') for $e->finish();
    } else { walk($_, $depth + 1, 'C ') for $e->children() } }
  else { print "$ind$label", ref $e, " sig=$sig '", esc($e->content()), "'", attrs($e), "\n" } }
my @classes = qw(PPI::Token::Regexp::Match PPI::Token::Regexp::Substitute PPI::Token::QuoteLike::Regexp);
for my $f (@ARGV) { print "== $f\n";
  my $doc = eval { Perl::Critic::Document->new(-source => $f) } or next;
  my $found = $doc->find(sub { my $e = $_[1]; for my $c (@classes) { return 1 if $e->isa($c) } 0 }) || [];
  for my $elem (@$found) {
    print "@@ ", esc($elem->content()), "\n";
    my $re = eval { $doc->ppix_regexp_from_element($elem) };
    unless ($re) { print "DIED\n"; next }
    print 'failures=', $re->failures(), "\n";
    my $max = $re->max_capture_number(); print 'maxcap=', (defined $max ? $max : 'undef'), "\n";
    print 'mods:', join('', map { " $_=" . ($re->modifier_asserted($_) ? 1 : 0) } @MODS), "\n";
    print 'counts:', join('', map { " $_=" . ($re->modifier_asserted("$_*") || 0) } @WILD), "\n";
    print 'content=', esc($re->content()), "\n";
    walk($_, 0, 'C ') for $re->children(); } }
"#;

/// Each file's report, as `perlcritic --profile PROFILE FILE...` prints it
/// on stdout, its `Problem while critiquing` warning, or FATAL where a
/// policy dies (which ends a perlcritic run).
const CRITIC_PL: &str = r#"
use strict; use warnings;
use Perl::Critic; use Perl::Critic::Violation; use Perl::Critic::Utils qw(verbosity_to_format);
my ($profile, @files) = @ARGV;
my $critic = Perl::Critic->new(-profile => $profile);
my $verbosity = $critic->config->verbose();
$verbosity = 5 if $verbosity eq '4';
Perl::Critic::Violation::set_format(verbosity_to_format($verbosity));
for my $f (@files) {
    print "== $f\n";
    my @v = eval { $critic->critique($f) };
    if (Perl::Critic::Exception::Parse->caught()) { print "Problem while critiquing \"$f\": $@\n"; }
    elsif ($@) { print "FATAL\n"; }
    else { print @v; }
}
"#;

fn testdata_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/engines/perlcritic/testdata")
}

/// Every fixture: its path under `testdata/` and contents.
fn fixtures() -> Vec<(String, Vec<u8>)> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, Vec<u8>)>) {
        for entry in std::fs::read_dir(dir).expect("read testdata") {
            let path = entry.expect("testdata entry").path();
            let name = format!(
                "{prefix}{}",
                path.file_name().expect("name").to_string_lossy()
            );
            if path.is_dir() {
                walk(&path, &format!("{name}/"), out);
            } else {
                out.push((name, std::fs::read(&path).expect("read fixture")));
            }
        }
    }
    let mut files = Vec::new();
    walk(&testdata_dir(), "", &mut files);
    files.sort();
    files
}

struct Lcg(u64);

impl Lcg {
    const fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: usize) -> usize {
        let bound = u64::try_from(n.max(1)).expect("a usize fits a u64");
        usize::try_from(self.next() % bound).expect("a remainder below a usize bound")
    }
}

/// Fragments the mutator inserts: the tokens a Perl tokenizer trips on.
const INSERTS: &[&[u8]] = &[
    b"{",
    b"}",
    b"(",
    b")",
    b"[",
    b"]",
    b";",
    b"'",
    b"\"",
    b"`",
    b"/",
    b"<",
    b"<<",
    b"<<EOF\n",
    b"<<~EOT\n",
    b"=",
    b"#",
    b"$",
    b"@",
    b"%",
    b"&",
    b"*",
    b"-",
    b"::",
    b"x",
    b" x ",
    b"q{",
    b"qq(",
    b"qw(",
    b"s/",
    b"tr/",
    b"m{",
    b"qr<",
    b"sub ",
    b"sub foo ",
    b"sub (",
    b"my ",
    b"local ",
    b"if ",
    b"foreach ",
    b"for my $x ",
    b"=pod\n",
    b"=cut\n",
    b"__END__\n",
    b"__DATA__\n",
    b"\n",
    b" ",
    b"\\",
    b"->",
    b"=>",
    b",",
    b".",
    b"..",
    b"?",
    b":",
    b"$_",
    b"@_",
    b"$#a",
    b"${",
    b"$$",
    b"0777",
    b"0x1F",
    b"1.5e3",
    b"v5.10",
    b"open(FH, $f);",
    b"opendir(DH, $d);",
    b"return undef;",
    b"return sort @a;",
    b"eval $x;",
    b"bless {};",
    b"select(undef, undef, undef, 0.1);",
    b"<*.c>",
    b"-t STDIN",
    b"binmode $fh, ':utf8';",
    b"no strict 'refs';",
    b"use strict;",
    b"use 5.012;",
    b"use v5.36;",
    b"require 'foo.pl';",
    b"package Foo::Bar;",
    b"map { $_++ } @a;",
    b"my $x = 1 if $y;",
    b"for $i (@a) {}",
    b"sub foo($$) {}",
    b"use feature 'signatures';",
    b"use feature 'try';",
    b"try {",
    b"use Switch;",
    b"## no critic\n",
    b"## no critic (RequireUseStrict)\n",
    b"## use critic\n",
    b"#line 10 \"x.pl\"\n",
    b"\xc3\xa9",
    b"BEGIN {",
    b"LABEL: ",
    b"print <<'X';\nfoo\nX\n",
    b"$a->@*",
    b": ",
];

/// One to three of: a line deleted, duplicated or swapped, a character
/// deleted, a stretch doubled, a piece of Perl inserted. PPI's guesses
/// (regex or division, hash or block, prototype or signature) and the
/// policies' corner cases are where a port diverges first.
fn mutate(source: &[u8], rng: &mut Lcg) -> Vec<u8> {
    let mut data = source.to_vec();
    for _ in 0..=rng.below(3) {
        let mut lines: Vec<Vec<u8>> = data.split(|&c| c == b'\n').map(<[u8]>::to_vec).collect();
        match rng.below(7) {
            0 if lines.len() > 1 => {
                lines.remove(rng.below(lines.len()));
                data = lines.join(&b'\n');
            }
            1 => {
                let i = rng.below(lines.len());
                let copy = lines[i].clone();
                lines.insert(i, copy);
                data = lines.join(&b'\n');
            }
            2 if lines.len() > 1 => {
                let (i, j) = (rng.below(lines.len()), rng.below(lines.len()));
                lines.swap(i, j);
                data = lines.join(&b'\n');
            }
            3 if !data.is_empty() => {
                data.remove(rng.below(data.len()));
            }
            4 if !data.is_empty() => {
                let i = rng.below(data.len());
                let j = (i + 1 + rng.below(40)).min(data.len());
                let stretch = data[i..j].to_vec();
                data.splice(i..i, stretch);
            }
            _ => {
                let i = rng.below(data.len() + 1);
                let insert = INSERTS[rng.below(INSERTS.len())];
                data.splice(i..i, insert.iter().copied());
            }
        }
    }
    data
}

/// The fixtures (and mutants of them), written to a fresh directory; the
/// file names are relative to it.
struct Corpus {
    dir: tempfile::TempDir,
    files: Vec<String>,
}

fn corpus(mutants: bool) -> Corpus {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut rng = Lcg(0x5EED_CAFE);
    let mut files = Vec::new();
    let mut write = |name: String, bytes: &[u8]| {
        let path = dir.path().join(&name);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("mkdir");
        std::fs::write(&path, bytes).expect("write");
        files.push(name);
    };
    for (name, contents) in fixtures() {
        let mut names = vec![name.clone()];
        if let Some(stem) = name.strip_suffix(".pl").filter(|s| s.starts_with("case")) {
            names.push(format!("{stem}.pm"));
        }
        for name in names {
            write(name.clone(), &contents);
            if mutants {
                for i in 0..MUTANTS_PER_FIXTURE {
                    write(format!("mutants/M{i}-{name}"), &mutate(&contents, &mut rng));
                }
            }
        }
    }
    files.sort();
    Corpus { dir, files }
}

/// Run a Perl script over the corpus; its output, by file.
fn run_perl(script: &str, args: &[&str], corpus: &Corpus) -> BTreeMap<String, String> {
    let check = |module: &str, expected: &str| {
        let out = Command::new("perl")
            .args([format!("-M{module}"), "-e".to_string(), format!("print ${module}::VERSION")])
            .output()
            .unwrap_or_else(|e| panic!("perl is not installed ({e}): install it; missing tools fail tests, they never skip"));
        let version = String::from_utf8_lossy(&out.stdout);
        assert_eq!(
            version,
            expected,
            "the engine ports {module} {expected}, the installed one is {version:?} (stderr: {})",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    check("Perl::Critic", PERL_CRITIC_VERSION);
    check("PPI", PPI_VERSION);
    let script_path = corpus.dir.path().join("reference.pl");
    std::fs::write(&script_path, script).expect("write the script");
    let out = Command::new("perl")
        .current_dir(corpus.dir.path())
        .arg(&script_path)
        .args(args)
        .args(&corpus.files)
        .output()
        .expect("run perl");
    assert!(
        out.status.success(),
        "the reference script failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    split_by_file(&String::from_utf8_lossy(&out.stdout))
}

fn split_by_file(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut current: Option<(String, String)> = None;
    for line in text.split_inclusive('\n') {
        if let Some(name) = line.strip_prefix("== ") {
            if let Some((file, body)) = current.take() {
                out.insert(file, body);
            }
            current = Some((name.trim_end_matches('\n').to_string(), String::new()));
        } else if let Some((_, body)) = current.as_mut() {
            body.push_str(line);
        }
    }
    if let Some((file, body)) = current {
        out.insert(file, body);
    }
    out
}

/// The tree of a source, one element per line, as `DUMP_PL` prints PPI's.
fn dump_tree(source: &[u8], name: &str) -> String {
    match parse(source, name.as_bytes()) {
        Ok(doc) => {
            let mut out = String::new();
            dump_node(&doc, DOCUMENT, 0, &mut out);
            out
        }
        Err(e) => format!("ERROR: {e}\n"),
    }
}

fn dump_node(doc: &Doc, id: usize, depth: usize, out: &mut String) {
    let elem = &doc.elems[id];
    let indent = "  ".repeat(depth);
    if elem.class.is_token() {
        let loc = elem
            .location
            .map(|l| format!(" @{}:{}:{}", l.line, l.character, l.logical_line))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "{indent}{} {}{loc}",
            elem.class.name(),
            escape(&elem.content)
        );
        return;
    }
    let _ = writeln!(out, "{indent}{}", elem.class.name());
    if let Some(start) = elem.start {
        dump_node(doc, start, depth + 1, out);
    }
    for &child in &elem.children {
        dump_node(doc, child, depth + 1, out);
    }
    if let Some(finish) = elem.finish {
        dump_node(doc, finish, depth + 1, out);
    }
}

fn escape(s: &[u8]) -> String {
    let mut out = String::from("'");
    for &c in s {
        match c {
            b'\n' => out.push_str("\\n"),
            b'\t' => out.push_str("\\t"),
            b'\\' => out.push_str("\\\\"),
            b'\'' => out.push_str("\\'"),
            0x20..=0x7e => out.push(c as char),
            _ => {
                let _ = write!(out, "\\x{c:02x}");
            }
        }
    }
    out.push('\'');
    out
}

/// The engine's report on a file, in `CRITIC_PL`'s form.
fn engine_report(name: &str, source: &[u8], profile: &profile::Profile) -> String {
    match check_file(name, source, profile) {
        Outcome::Violations(lines) => String::from_utf8_lossy(&lines.concat()).into_owned(),
        Outcome::ParseError(message) => format!("{message}\n"),
        Outcome::Fatal(_) => "FATAL\n".to_string(),
    }
}

fn assert_same(expected: &BTreeMap<String, String>, actual: &BTreeMap<String, String>, what: &str) {
    let differences: Vec<String> = expected
        .iter()
        .filter(|(file, e)| actual.get(*file) != Some(e))
        .map(|(file, e)| {
            format!(
                "{file}\n--- reference\n{e}--- engine\n{}",
                actual.get(file).map_or("(none)", String::as_str)
            )
        })
        .collect();
    assert!(
        differences.is_empty() && expected.len() == actual.len(),
        "{what}: {} of {} files differ:\n{}",
        differences.len(),
        expected.len(),
        differences.join("\n")
    );
}

fn critique_matches_perl_critic(profile_text: &str, mutants: bool) {
    let corpus = corpus(mutants);
    let profile_path = corpus.dir.path().join("profile.rc");
    std::fs::write(&profile_path, profile_text).expect("write the profile");
    let expected = run_perl(
        CRITIC_PL,
        &[profile_path.to_str().expect("utf-8 path")],
        &corpus,
    );
    let profile = profile::load(profile_text).expect("the profile");
    let actual: BTreeMap<String, String> = corpus
        .files
        .iter()
        .map(|name| {
            let source = std::fs::read(corpus.dir.path().join(name)).expect("read");
            (name.clone(), engine_report(name, &source, &profile))
        })
        .collect();
    assert_same(&expected, &actual, "perlcritic");
}

#[test]
fn trees_match_ppi() {
    let corpus = corpus(true);
    let expected = run_perl(DUMP_PL, &[], &corpus);
    let actual: BTreeMap<String, String> = corpus
        .files
        .iter()
        .map(|name| {
            let source = std::fs::read(corpus.dir.path().join(name)).expect("read");
            (name.clone(), dump_tree(&source, name))
        })
        .collect();
    assert_same(&expected, &actual, "PPI");
}

/// The fleet's shared `.perlcriticrc`.
/// Every string of a source as `QUOTELIKE_PL` prints it.
fn dump_strings(source: &[u8], name: &str) -> String {
    let Ok(doc) = parse(source, name.as_bytes()) else {
        return String::new();
    };
    let classes = [
        Class::Quote,
        Class::QuoteLikeBacktick,
        Class::QuoteLikeCommand,
        Class::QuoteLikeReadline,
        Class::HereDoc,
    ];
    let mut out = String::new();
    for elem in doc.find(DOCUMENT, |d, e| Some(classes.iter().any(|&c| d.isa(e, c)))) {
        let q = regexps::parse_string(&doc, elem);
        let _ = writeln!(
            out,
            "{} interpolates={} failures={}",
            escape(&doc.content(elem)),
            u8::from(q.interpolates()),
            q.failures()
        );
        for token in q.tokens() {
            let _ = writeln!(out, "  {} {}", token.class.name(), escape(&token.content));
        }
        for code in q.interpolation_ppi_sources() {
            let _ = writeln!(out, "  ppi {}", escape(&code));
        }
    }
    out
}

#[test]
fn strings_match_ppix_quotelike() {
    let corpus = corpus(true);
    let expected = run_perl(QUOTELIKE_PL, &[], &corpus);
    let actual: BTreeMap<String, String> = corpus
        .files
        .iter()
        .map(|name| {
            let source = std::fs::read(corpus.dir.path().join(name)).expect("read");
            (name.clone(), dump_strings(&source, name))
        })
        .collect();
    assert_same(&expected, &actual, "PPIx::QuoteLike");
}

/// `esc` of `REGEXP_PL`.
fn regexp_escape(s: &[u8]) -> String {
    let mut out = String::new();
    for &b in s {
        if (0x20..=0x7e).contains(&b) && b != b'\\' {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "\\x{b:02X}");
        }
    }
    out
}

/// `attrs` of `REGEXP_PL`.
fn regexp_attributes(re: &Regexp, id: NodeId, out: &mut String) {
    let class = re.class(id);
    if class.isa(RegexpClass::StructureCapture) {
        match re.capture_number(id) {
            Some(n) => {
                let _ = write!(out, " num={n}");
            }
            None => out.push_str(" num=undef"),
        }
    }
    if class.isa(RegexpClass::StructureNamedCapture) {
        let _ = write!(out, " name='{}'", regexp_escape(&re.capture_name(id)));
    }
    if class.isa(RegexpClass::TokenReference) {
        let named = re.reference_is_named(id);
        let name = if named {
            regexp_escape(&re.reference_name(id))
        } else {
            "undef".to_owned()
        };
        let abs = re
            .reference_absolute_signed(id)
            .map_or_else(|| "undef".to_owned(), |a| a.to_string());
        let _ = write!(
            out,
            " named={} name='{name}' abs={abs} rel={}",
            u8::from(named),
            u8::from(re.reference_is_relative(id)),
        );
    }
    if class.isa(RegexpClass::TokenCode) {
        let _ = write!(out, " ppi='{}'", regexp_escape(&re.code_ppi_source(id)));
    }
}

/// `walk` of `REGEXP_PL`.
fn regexp_walk(re: &Regexp, id: NodeId, depth: usize, label: &str, out: &mut String) {
    let ind = "  ".repeat(depth);
    let class = re.class(id);
    let sig = u8::from(re.significant(id));
    if class.isa(RegexpClass::Node) {
        let _ = write!(out, "{ind}{label}{} sig={sig}", class.perl_name());
        regexp_attributes(re, id, out);
        out.push('\n');
        let parts = if class.isa(RegexpClass::Structure) {
            vec![
                ("S ", re.start(id)),
                ("T ", re.type_elements(id)),
                ("C ", re.children(id)),
                ("F ", re.finish(id)),
            ]
        } else {
            vec![("C ", re.children(id))]
        };
        for (l, kids) in parts {
            for k in kids {
                regexp_walk(re, k, depth + 1, l, out);
            }
        }
    } else {
        let _ = write!(
            out,
            "{ind}{label}{} sig={sig} '{}'",
            class.perl_name(),
            regexp_escape(&re.content(id))
        );
        regexp_attributes(re, id, out);
        out.push('\n');
    }
}

/// Every regular expression of a source as `REGEXP_PL` prints it.
fn dump_regexps(source: &[u8], name: &str) -> String {
    let Ok(doc) = parse(source, name.as_bytes()) else {
        return String::new();
    };
    let critic = CriticDoc::new(doc, name.as_bytes(), &[]);
    let classes = [
        Class::RegexpMatch,
        Class::RegexpSubstitute,
        Class::QuoteLikeRegexp,
    ];
    let mut out = String::new();
    let elems = critic
        .doc
        .find(DOCUMENT, |d, e| Some(classes.iter().any(|&c| d.isa(e, c))));
    for elem in elems {
        let _ = writeln!(out, "@@ {}", regexp_escape(&critic.doc.content(elem)));
        let Ok(re) = regexps::regexp_of(&critic, elem) else {
            out.push_str("DIED\n");
            continue;
        };
        let _ = writeln!(out, "failures={}", re.failures());
        match re.try_max_capture_number() {
            Some(n) => {
                let _ = writeln!(out, "maxcap={n}");
            }
            None => out.push_str("maxcap=undef\n"),
        }
        out.push_str("mods:");
        for m in [
            "i", "m", "s", "x", "xx", "g", "e", "r", "p", "n", "a", "aa", "u", "l", "d", "c", "o",
        ] {
            let _ = write!(out, " {m}={}", u8::from(re.modifier_asserted(m.as_bytes())));
        }
        out.push_str("\ncounts:");
        for m in b"imsxgerpncoadlu" {
            let _ = write!(out, " {}={}", char::from(*m), re.modifier_count(*m));
        }
        let _ = write!(out, "\ncontent={}\n", regexp_escape(&re.content(re.root())));
        for k in re.children(re.root()) {
            regexp_walk(&re, k, 0, "C ", &mut out);
        }
    }
    out
}

#[test]
fn regexps_match_ppix_regexp() {
    let corpus = corpus(true);
    let expected = run_perl(REGEXP_PL, &[], &corpus);
    let actual: BTreeMap<String, String> = corpus
        .files
        .iter()
        .map(|name| {
            let source = std::fs::read(corpus.dir.path().join(name)).expect("read");
            (name.clone(), dump_regexps(&source, name))
        })
        .collect();
    assert_same(&expected, &actual, "PPIx::Regexp");
}

#[test]
fn fleet_profile_matches_perl_critic() {
    critique_matches_perl_critic(
        "# The fleet's profile.\nseverity = 5\nverbose = %f:%l:%c: [%p] %m\\n\n",
        true,
    );
}

/// Every format field, widths and truncation included.
#[test]
fn format_fields_match_perl_critic() {
    critique_matches_perl_critic(
        "verbose = %f|%F|%g|%G|%l|%L|%c|%C|%s|%p|%P|%m|%e|%r|%-30m|%5l|%.6p|%{x}s|%%|%n|%t|%q\\n\n",
        false,
    );
}

/// Policy parameters, a disabled policy, and severities.
#[test]
fn policy_parameters_match_perl_critic() {
    critique_matches_perl_critic(
        "severity = 5
verbose = 8

[BuiltinFunctions::ProhibitStringyEval]
allow_includes = 1

[ValuesAndExpressions::ProhibitLeadingZeros]
strict = 1

[TestingAndDebugging::ProhibitNoStrict]
allow = refs VARS

[TestingAndDebugging::RequireUseStrict]
equivalent_modules = My::Strict Foo
maximum_violations_per_document = 3

[Modules::ProhibitEvilModules]
modules = Foo::Bar /^Evil/ {Evil found} Switch

[ControlStructures::ProhibitMutatingListFunctions]
add_list_funcs = mymap first

[-InputOutput::ProhibitTwoArgOpen]

[InputOutput::ProhibitInteractiveTest]
severity = 4

[Perl::Critic::Policy::Subroutines::ProhibitNestedSubs]
severity = gentle
",
        true,
    );
}

/// `severity = 4`, plain: the 50 policies of severities 5 and 4.
#[test]
fn severity_four_matches_perl_critic() {
    critique_matches_perl_critic("severity = 4\nverbose = %f:%l:%c: [%p] %m%n\n", true);
    critique_matches_perl_critic("severity = stern\nverbose = [%p] %C at %L (%r)%n\n", false);
}

/// The severity-4 policies, raised to the threshold the way a profile
/// enables them one by one.
#[test]
fn ported_severity_four_policies_match_perl_critic() {
    critique_matches_perl_critic(
        "severity = 5
verbose = %f:%l:%c: [%p] %m (%e) (%s)\\n

[InputOutput::ProhibitExplicitStdin]
severity = 5
[Modules::ProhibitMultiplePackages]
severity = 5
[ValuesAndExpressions::ProhibitConstantPragma]
severity = 5
[BuiltinFunctions::RequireBlockGrep]
severity = 5
[BuiltinFunctions::RequireBlockMap]
severity = 5
[ControlStructures::ProhibitLabelsWithSpecialBlockNames]
severity = 5
[InputOutput::ProhibitOneArgSelect]
severity = 5
[ControlStructures::ProhibitYadaOperator]
severity = 5
[InputOutput::ProhibitReadlineInForLoop]
severity = 5
[Modules::RequireEndWithOne]
severity = 5
[TestingAndDebugging::RequireUseWarnings]
severity = 5
[TestingAndDebugging::ProhibitNoWarnings]
severity = 5
[Modules::RequireExplicitPackage]
severity = 5
[ControlStructures::ProhibitUnreachableCode]
severity = 5
[Subroutines::ProhibitBuiltinHomonyms]
severity = 5
[Objects::ProhibitIndirectSyntax]
severity = 5
[TestingAndDebugging::ProhibitProlongedStrictureOverride]
severity = 5
[Variables::ProhibitAugmentedAssignmentInDeclaration]
severity = 5
[ValuesAndExpressions::ProhibitMixedBooleanOperators]
severity = 5
[Variables::ProhibitMatchVars]
severity = 5
[Variables::RequireNegativeIndices]
severity = 5
[Variables::RequireLocalizedPunctuationVars]
severity = 5
[Modules::ProhibitAutomaticExportation]
severity = 5
[Subroutines::RequireFinalReturn]
severity = 5
[ValuesAndExpressions::ProhibitCommaSeparatedStatements]
severity = 5
[InputOutput::RequireBriefOpen]
severity = 5
[Subroutines::RequireArgUnpacking]
severity = 5
[CodeLayout::RequireConsistentNewlines]
severity = 5
",
        true,
    );
}

/// The parameters of the severity-4 policies.
#[test]
fn severity_four_parameters_match_perl_critic() {
    critique_matches_perl_critic(
        "only = 1
verbose = %f:%l:%c: [%p] %m\\n

[TestingAndDebugging::RequireUseWarnings]
severity = 5
equivalent_modules = My::Warnings Other::One
[TestingAndDebugging::ProhibitNoWarnings]
severity = 5
allow = Once, experimental::signatures VOID recursion
[Modules::RequireExplicitPackage]
severity = 5
exempt_scripts = 0
allow_import_of = Carp Allowed::One
[Subroutines::ProhibitBuiltinHomonyms]
severity = 5
allow = open allowed index
[Objects::ProhibitIndirectSyntax]
severity = 5
forbid = create build
[InputOutput::RequireBriefOpen]
severity = 5
lines = 2
[Subroutines::RequireArgUnpacking]
severity = 5
short_subroutine_statements = 1
allow_subscripts = 1
allow_delegation_to = My::Delegate:: allowed_sub
allow_closures = 1
[Subroutines::RequireFinalReturn]
severity = 5
terminal_funcs = my_die print
terminal_methods = fatal
[Variables::RequireLocalizedPunctuationVars]
severity = 5
allow = $/ @ARGV %ENV $allowed::thing $0
[TestingAndDebugging::ProhibitProlongedStrictureOverride]
severity = 5
statements = 5
[Variables::ProhibitAugmentedAssignmentInDeclaration]
severity = 5
allow_our = 1
",
        true,
    );
    critique_matches_perl_critic(
        "only = 1
verbose = %f:%l:%c: [%p] %m\\n

[TestingAndDebugging::RequireUseWarnings]
severity = 5
maximum_violations_per_document = no_limit
[TestingAndDebugging::ProhibitNoWarnings]
severity = 5
allow_with_category_restriction = 1
[InputOutput::RequireBriefOpen]
severity = 5
lines = 30
[ValuesAndExpressions::ProhibitCommaSeparatedStatements]
severity = 5
allow_last_statement_to_be_comma_separated_in_map_and_grep = 1
[TestingAndDebugging::ProhibitProlongedStrictureOverride]
severity = 5
statements = 1
[Modules::RequireExplicitPackage]
severity = 5
maximum_violations_per_document = 3
",
        false,
    );
}

/// The ported policies of severity 3, raised to the threshold one by one.
#[test]
fn ported_severity_three_policies_match_perl_critic() {
    critique_matches_perl_critic(
        "severity = 5
verbose = %f:%l:%c: [%p] %m (%e) (%s)\\n

[ValuesAndExpressions::ProhibitImplicitNewlines]
severity = 5
[Miscellanea::ProhibitFormats]
severity = 5
[BuiltinFunctions::ProhibitUniversalCan]
severity = 5
[BuiltinFunctions::ProhibitUniversalIsa]
severity = 5
[BuiltinFunctions::ProhibitVoidGrep]
severity = 5
[BuiltinFunctions::ProhibitVoidMap]
severity = 5
[ClassHierarchies::ProhibitAutoloading]
severity = 5
[ClassHierarchies::ProhibitExplicitISA]
severity = 5
[Variables::ProtectPrivateVars]
severity = 5
[ValuesAndExpressions::RequireQuotedHeredocTerminator]
severity = 5
[InputOutput::ProhibitJoinedReadline]
severity = 5
[Miscellanea::ProhibitUnrestrictedNoCritic]
severity = 5
[ValuesAndExpressions::ProhibitSpecialLiteralHeredocTerminator]
severity = 5
[Variables::RequireInitializationForLocalVars]
severity = 5
[ValuesAndExpressions::ProhibitVersionStrings]
severity = 5
[InputOutput::RequireCheckedOpen]
severity = 5
[BuiltinFunctions::RequireSimpleSortBlock]
severity = 5
[InputOutput::ProhibitBacktickOperators]
severity = 5
[BuiltinFunctions::ProhibitLvalueSubstr]
severity = 5
[BuiltinFunctions::ProhibitShiftRef]
severity = 5
[Modules::ProhibitExcessMainComplexity]
severity = 5
[Subroutines::ProhibitExcessComplexity]
severity = 5
[ControlStructures::ProhibitCascadingIfElse]
severity = 5
[ControlStructures::ProhibitDeepNests]
severity = 5
[BuiltinFunctions::ProhibitComplexMappings]
severity = 5
[CodeLayout::ProhibitHardTabs]
severity = 5
[Variables::ProhibitReusedNames]
severity = 5
[TestingAndDebugging::RequireTestLabels]
severity = 5
[Modules::ProhibitConditionalUseStatements]
severity = 5
[NamingConventions::ProhibitAmbiguousNames]
severity = 5
[Variables::ProhibitPackageVars]
severity = 5
[ControlStructures::ProhibitNegativeExpressionsInUnlessAndUntilConditions]
severity = 5
[Subroutines::ProhibitManyArgs]
severity = 5
[ValuesAndExpressions::ProhibitMismatchedOperators]
severity = 5
[ValuesAndExpressions::ProhibitComplexVersion]
severity = 5
[Subroutines::ProtectPrivateSubs]
severity = 5
[ValuesAndExpressions::ProhibitQuotesAsQuotelikeOperatorDelimiters]
severity = 5
[ErrorHandling::RequireCarping]
severity = 5
[ErrorHandling::RequireCheckingReturnValueOfEval]
severity = 5
[RegularExpressions::ProhibitCaptureWithoutTest]
severity = 5
",
        true,
    );
}

/// The parameters of the severity-3 policies.
#[test]
fn severity_three_parameters_match_perl_critic() {
    critique_matches_perl_critic(
        "only = 1
verbose = %f:%l:%c: [%p] %m (%e)\\n

[InputOutput::ProhibitBacktickOperators]
severity = 5
only_in_void_context = 1
[InputOutput::RequireCheckedOpen]
severity = 5
autodie_modules = My::Autodie
[Miscellanea::ProhibitUnrestrictedNoCritic]
severity = 5
[Modules::ProhibitExcessMainComplexity]
severity = 5
max_mccabe = 3
[Subroutines::ProhibitExcessComplexity]
severity = 5
max_mccabe = 2
[ControlStructures::ProhibitCascadingIfElse]
severity = 5
max_elsif = 1
[ControlStructures::ProhibitDeepNests]
severity = 5
max_nests = 2
[BuiltinFunctions::ProhibitComplexMappings]
severity = 5
max_statements = 2
[CodeLayout::ProhibitHardTabs]
severity = 5
allow_leading_tabs = 0
[Variables::ProhibitReusedNames]
severity = 5
allow = $x
[TestingAndDebugging::RequireTestLabels]
severity = 5
modules = My::Test
[NamingConventions::ProhibitAmbiguousNames]
severity = 5
forbid = x y self
[Variables::ProhibitPackageVars]
severity = 5
packages = Some::Pkg
add_packages = Other
[Subroutines::ProhibitManyArgs]
severity = 5
max_arguments = 2
skip_object = 1
[ValuesAndExpressions::ProhibitComplexVersion]
severity = 5
forbid_use_version = 1
[Subroutines::ProtectPrivateSubs]
severity = 5
private_name_regex = \\b_[a-z]+\\b
allow = Other::Pkg::_private
[ValuesAndExpressions::ProhibitQuotesAsQuotelikeOperatorDelimiters]
severity = 5
single_quote_allowed_operators = q tr
double_quote_allowed_operators = qq y
back_quote_allowed_operators = qw
[ErrorHandling::RequireCarping]
severity = 5
allow_messages_ending_with_newlines = 0
allow_in_main_unless_in_subroutine = 1
[RegularExpressions::ProhibitCaptureWithoutTest]
severity = 5
exception_source = fatal
",
        true,
    );
    critique_matches_perl_critic(
        "only = 1
force = 1
verbose = %f:%l:%c: [%p] %m\\n

[Miscellanea::ProhibitUnrestrictedNoCritic]
severity = 5
[InputOutput::ProhibitBacktickOperators]
severity = 5
",
        false,
    );
}

/// `only`, `include`, `exclude`, `force`, `top`, program extensions and a
/// numbered format.
#[test]
fn severity_three_matches_perl_critic() {
    critique_matches_perl_critic(
        "severity = 3
verbose = %f:%l:%c: [%p] %m (%e) (%s)\\n
",
        true,
    );
}

#[test]
fn regexp_policy_parameters_match_perl_critic() {
    critique_matches_perl_critic(
        "severity = 5
verbose = %f:%l:%c: [%p] %m (%e) (%s)\\n

[RegularExpressions::RequireExtendedFormatting]
severity = 5
minimum_regex_length_to_complain_about = 6
strict = 1
[RegularExpressions::ProhibitComplexRegexes]
severity = 5
max_characters = 12
[RegularExpressions::ProhibitUnusedCapture]
severity = 5
[Variables::ProhibitUnusedVariables]
severity = 5
[Subroutines::ProhibitUnusedPrivateSubroutines]
severity = 5
private_name_regex = _[a-z]\\w*
allow = _keep_me _also_kept
skip_when_using = Moose Class::Std
allow_name_regex = _build_\\w+
",
        false,
    );
}

#[test]
fn global_options_match_perl_critic() {
    critique_matches_perl_critic(
        "only = 1
include = NoStrict ReturnSort
exclude = TwoArg
verbose = 9

[Subroutines::ProhibitExplicitReturnUndef]
[InputOutput::ProhibitTwoArgOpen]
[TestingAndDebugging::RequireUseStrict]
[Modules::RequireFilenameMatchesPackage]
",
        false,
    );
    critique_matches_perl_critic(
        "severity = gentle\nforce = 1\ntop = 3\nprogram-extensions = .pm\nverbose = 5\n",
        false,
    );
}

/// The fixtures cover what they are for: every policy reports somewhere,
/// a file fails to parse, and a policy dies.
#[test]
fn fixtures_exercise_every_policy_and_failure() {
    let corpus = corpus(false);
    // Every ported policy, whatever its severity: each is raised to the
    // threshold by name.
    let mut profile_text = String::from("verbose = [%p]\\n\n");
    for policy in super::policies::Policy::ALL {
        writeln!(profile_text, "[{}]\nseverity = 5", policy.short_name()).expect("write");
    }
    let profile = profile::load(&profile_text).expect("the profile");
    let mut all = String::new();
    for name in &corpus.files {
        let source = std::fs::read(corpus.dir.path().join(name)).expect("read");
        all.push_str(&engine_report(name, &source, &profile));
    }
    for policy in super::policies::Policy::ALL {
        assert!(
            all.contains(&format!("[{}]", policy.short_name())),
            "no fixture triggers {}",
            policy.short_name()
        );
    }
    assert!(
        all.contains("Can't parse code: Encountered unexpected character"),
        "no fixture fails to parse"
    );
    assert!(all.contains("FATAL"), "no fixture makes a policy die");
}

#[test]
fn profiles_enabling_unported_policies_are_errors() {
    profile::load("severity = 3\n").expect("every policy of severity 3 is ported");
    let err = profile::load("severity = 2\n").expect_err("severity 2 enables unported policies");
    assert!(
        format!("{err:#}").contains("does not implement policy"),
        "{err:#}"
    );
    let err = profile::load("[ValuesAndExpressions::ProhibitMagicNumbers]\nseverity = 5\n")
        .expect_err("an unported policy raised to the threshold");
    assert!(
        format!("{err:#}").contains("ValuesAndExpressions::ProhibitMagicNumbers"),
        "{err:#}"
    );
    let err = profile::load("theme = core\n").expect_err("themes");
    assert!(format!("{err:#}").contains("theme"), "{err:#}");
    let err = profile::load("colour-blind = 1\n").expect_err("an unknown option");
    assert!(format!("{err:#}").contains("colour-blind"), "{err:#}");
    // Naming a policy enables it, but its severity still has to reach
    // the threshold (Perl::Critic's `_load_policies` checks it after).
    profile::load("[CodeLayout::ProhibitHardTabs]\nmax_tabs = 2\n").expect("below the threshold");
    profile::load("[-CodeLayout::ProhibitHardTabs]\n").expect("a disabled unported policy");
    profile::load("severity = 2\n[-CodeLayout::ProhibitHardTabs]\n")
        .expect_err("other severity-2 policies");
}
