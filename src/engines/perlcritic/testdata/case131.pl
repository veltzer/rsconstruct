use strict;
use warnings;
my ($a, $b, $c) = (1, 0, 1);
my $r = $a || $b or $c;
my $s = $a && $b and $c;
my $t = !$a or $b;
my $u = not $a or $b;
my $v = $a || $b && $c;
$a ||= $b or die;
$a //= $b and print;
print "x" if not $a && $b;
if ($a || $b and $c) { print "y"; }
while (!$a or $b) { last; }
my @l = (($a or $b), !$c);
foo($a || $b) or die;
sub f { return $a || $b or $c; }
die "x" unless $a and do { $b || $c };
my $w = $a and $b;
my $x = $a // $b or $c;
