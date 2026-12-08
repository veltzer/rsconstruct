use strict;
my @a = (1, 2, 3);
my @b = grep { $_ > 1 } @a;
my @c = grep $_ > 1, @a;
my @d = grep /x/, @a;
my @e = grep(/x/, @a);
my @f = grep({ $_ } @a);
my @g = map { $_ * 2 } @a;
my @h = map $_ * 2, @a;
my @i = map(lc, @a);
my @j = map({ lc } @a);
my @k = map +{ a => $_ }, @a;
my @l = map { +{ a => $_ } } @a;
my %h = (grep => 1, map => 2);
my $m = $h{grep} + $h{map};
my $o = Foo->grep(1);
my $p = Foo->map(1);
sub grep { return }
sub map { return }
my @q = grep;
my @r = map;
my @s = grep ( $_, @a );
my @t = map { $_ } grep $_, @a;
&grep(1);
my @u = (map => 1);
