#!/usr/bin/perl
# Severity 3, fourth round.
use strict;
use warnings;

package Local::Pkg;
use version; our $VERSION = qv('1.2.3');
our $VERSION = $Other::Module::VERSION;
our $VERSION = "$Some::Thing::VERSION";
our $VERSION = Other::Module->VERSION;
($VERSION) = $Local::Pkg::X;
our $VERSION = '1.0';
use Foo; our $VERSION = $Foo::VERSION;
my $x = $VERSION;

if ($x == 'a') { 1 }
if ($x eq 1) { 1 }
if ($x != 'b' . 'c') { 1 }
if (-f $x == 1) { 1 }
if (-s $x eq 'a') { 1 }
my $n = 'nan' + 0;
my $m = 0 + 'inf';
my $r = $x x 3 . 'a';
my $s = 'a' x 3 eq 'aaa';
my $t = $x + 1;
my $u = 'a' . 1;
my $v = 1 .= 2;
my $w = $x - - 1;

Other::Pkg::_private();
Other::Pkg->_private_method;
$obj->_private;
SUPER::_parent();
__PACKAGE__->_mine;
shift->_mine;
POSIX::_exit(0);
require Foo::_Bar;
_local_helper();

my $q1 = q'single';
my $q2 = qq"double";
my $q3 = qw`back`;
my $q4 = m'ok';
my $q5 = s'a'b';
my $q6 = qr"no";
my $q7 = tr'a'b';
my $q8 = y"a"b";
my $q9 = qx`cmd`;

die "no newline";
die "newline\n";
die 'literal\n';
die "a", "b\n";
die("list", "end\n");
warn $x;
warn <<EOT;
heredoc
EOT
die $x if $x;
die 'ok' . "\n";
sub in_sub { die "inside" }
$obj->die("method");

eval { 1 };
eval { 1 } or die;
my $e = eval { 1 };
return eval { 1 };
if (eval { 1 }) { 1 }
if (eval { 1 }, 1) { 1 }
foreach my $i (eval { 1 }) { 1 }
for (my $i = 0; eval { 1 }; $i++) { 1 }
print 1 if eval { 1 };
my @g = grep { eval { 1 } } @x;
my $y = (1, eval { 1 });
eval { 1 } ? 1 : 0;
eval { 1 } // 2;
(eval { 1 });
1;
