use strict;
use warnings;
my ($a, $b, $c) = (1, 2, 3);
$a = 1, $b = 2;
my @l = (1, 2, 3);
my %h = (a => 1, b => 2);
print 1, 2;
foo(1, 2);
foo 1, 2;
for ($a = 0, $b = 1; $a < 3; $a++, $b++) { print $a; }
for my $i (1, 2, 3) { print $i; }
$a++, $b++;
my @m = map { $_, 1 } @l;
my @g = grep { $_, 1 } @l;
return 1, 2;
push @l, 1, 2;
my $x = [1, 2];
my $y = { a => 1, b => 2 };
$a = scalar(@l), $b = 1;
my $z = shift, 1;
die "a", "b";
$a = foo(1), $b = 2;
open(my $fh, '<', 'x'), print "x";
time, print "x";
$h{a} = 1, $h{b} = 2 if $a;
