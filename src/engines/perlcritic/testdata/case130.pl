use strict;
use warnings;
my $a += 1;
my $b = 1;
our $c .= 'x';
local $_ ||= 2;
my ($d, $e) = (1, 2);
my $f //= 3;
state $g x= 3;
my $h **= 2;
my @i = map { $_ += 1 } 1, 2;
my $j = $b += 1;
our $k &&= 1;
my $l <<= 1;
my $m -= 1; my $n *= 2; my $o /= 2; my $p %= 2; my $q &= 1; my $r |= 1; my $s ^= 1; my $t >>= 1;
my $u;
for my $v (1) { $u += $v; }
