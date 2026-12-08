#!/usr/bin/perl
# Severity 3, third round.
use strict;
use warnings;
use Test::More;
use vars qw($Foo @bar %BAZ);
use vars qw($UPPER @CASE);

our $VERSION = '1.0';
our ($global, $OTHER);
our @EXPORT_OK;
print $Some::Pkg::var, $Some::Pkg::VAR, $Data::Dumper::Indent, $::top, @Other::list, %main::h;

ok(1);
ok(1, 'labelled');
is($x, 1);
is $x, 1, 'labelled';
cmp_ok($x, '==', 1);
pass();
fail('why');
is_deeply([], []);
$obj->ok(1);
my %h = (ok => 1);

if ($x) { use Foo; }
eval { use Bar; 1 };
my $y = $x && do { use Baz; 1 };
do { use Qux; 1 } if $x;
{ use Plain; }
if ($x) { use lib 'x'; use 5.010; }

my $last = 1;
my ($left, $right) = (1, 2);
my %record;
sub set { return }
sub close_it { return }
sub Foo::no { return }

unless (!$x) { print 1 }
print 1 unless $x ne 'a';
print 1 unless $x;
until ($x >= 3 && not $y) { $x++ }
$x++ until $x lt 'b' or $x cmp 'c';
my %u = (unless => 1);
$obj->unless(1);

sub many { my ($a, $b, $c, $d, $e, $f) = @_; return }
sub fewer { my ($self, $b, $c, $d, $e, $f) = @_; return }
sub shifty { my $self = shift; my $a = shift; my $b = shift; my $c = shift; my $d = shift; my $e = shift; return }
sub proto($$$$$$) { return }
sub grouped(\[$@%]$$$$$) { return }
sub sig ($self, $a, $b, $c, $d, $e) { return }
sub few { my ($a) = @_; return }
sub decl;
1;
