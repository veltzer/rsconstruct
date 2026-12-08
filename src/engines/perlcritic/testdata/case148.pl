#!/usr/bin/perl
# Severity 3, first round: each policy hit, and near misses.
use strict;
use warnings;
use v5.10;
require v5.6.1;
use Foo v1.2.3;
use lib v1.2;
use Bar 1.2;

our @ISA = ('Base');
push @ISA, 'Other';
my @isa = @Foo::ISA;
print $Some::_private, $Some::Pkg::_x, @Other::_list, $_plain, $Some::_;

my $text = "line one
line two";
my $single = 'a
b';
my $q = q{c
d};
my $ok = "no break\n";

format STDOUT =
@<<<<<
$text
.

if (UNIVERSAL::isa($text, 'HASH')) { print "isa\n" }
if (isa($text, 'HASH')) { print "isa\n" }
if (UNIVERSAL::can($text, 'foo')) { print "can\n" }
my $can = $text->can('foo');
my $isa = $text->isa('Foo');

grep { $_ } @isa;
map { $_ * 2 } @isa;
my @g = grep { $_ } @isa;
for (1) { map { $_ } @isa; print "x\n" }
print map { $_ } @isa;
sub last_map { map { $_ } @_ }

sub AUTOLOAD { return }
sub DESTROY { return }

print <<EOF;
unquoted
EOF
print <<"__END__";
special
__END__
print <<'__LINE__';
special
__LINE__
print <<~__FILE__;
    special
    __FILE__
print << "OK";
fine
OK

my $all = join q{}, <STDIN>;
my $some = join(q{,}, 'a', <$fh>);
my $none = join q{,}, @isa;

local $/;
local $| = 1;
local ($x, $y);
local $ENV{PATH} = '/bin';

open my $fh, '<', 'file';
open(my $fh2, '<', 'file') or die;
my $opened = open my $fh3, '<', 'x';
if (open my $fh4, '<', 'x') { print "ok\n" }
open my $fh5, '<', 'x' || die;
die unless (open my $fh6, '<', 'x');

my @s = sort { my $r = $a <=> $b; $r } @isa;
my @t = sort { $a <=> $b } @isa;
my @u = sort({ $a; $b } @isa);
my @v = sort @isa;

my $out = `ls`;
`ls`;
my $cmd = qx{ls};
qx{ls};

substr($text, 0, 1) = 'x';
substr($text, 0, 1) .= 'x';
my $sub = substr $text, 0, 1;
substr($text, 0, 1) eq 'a' or print "x\n";

my $ref = \shift;
my $ref2 = \ shift @isa;
my $ref3 = \do { shift };

## no critic
my $hidden = `ls`;
## use critic
my $narrow = `ls`; ## no critic (BacktickOperators)
my $wide = `ls`;  ## no critic
1;
