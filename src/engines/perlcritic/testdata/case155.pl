#!/usr/bin/perl
# Severity 3, second round.
use strict;
use warnings;

my $x = 1;
my $self = 2;
if ($x) { print 1 }
elsif ($x > 1) { print 2 }
elsif ($x > 2) { print 3 }
elsif ($x > 3) { print 4 }
else { print 5 }
unless ($x) { print 1 } elsif ($x) { print 2 } elsif ($x) { print 3 } elsif ($x) { print 4 }

for my $a (1) {
    for my $b (1) {
        while ($x) {
            if ($x) {
                unless ($x) {
                    if ($x) { print "deep\n" }
                }
            }
        }
    }
}

my @m = map { my $y = $_; $y * 2 } 1 .. 3;
my @n = map { if ($_) { 1 } } 1 .. 3;
my @o = map { $_ * 2 } 1 .. 3;
my @p = map({ $_; $_ } 1 .. 3);
my %h = (if => 1, else => 2, for => 3);
print $h{if}, $h{while};

sub complex {
    my ($self, $v) = @_;
    my $x = 2;
    {
        my $v = 3;
        my ($x, $other) = (4, 5);
        local $x = 6;
    }
    return 1 if $v && $x || $v and $x or $v xor $x;
    return 2 if $v ? 1 : 0;
    $v ||= 1; $v &&= 2; $v <<= 1; $v >>= 1;
    if ($v) { 1 } elsif ($v) { 2 } else { 3 }
    unless ($v) { 1 } until ($v) { 1 } while ($v) { 1 } for (1) { 1 } foreach (1) { 1 }
    if ($v) { 1 } if ($v) { 1 } if ($v) { 1 } if ($v) { 1 } if ($v) { 1 }
    return $v;
}

my $tabbed =	1;
	my $leading = 1;
my @w = qw(
	a
	b
);
my @w2 = qw(a	b);
my $re = qr{
	foo
}x;
my $re2 = qr{foo	bar}x;
my $re3 = qr{
	foo
};
# a comment	with a tab
print "tab\tescaped";
print "tab	here";

$x = 1 if $x; $x = 2 if $x; $x = 3 if $x; $x = 4 if $x; $x = 5 if $x;
$x = 1 if $x; $x = 2 if $x; $x = 3 if $x; $x = 4 if $x; $x = 5 if $x;
$x = 1 if $x; $x = 2 if $x; $x = 3 if $x; $x = 4 if $x; $x = 5 if $x;
$x = 1 if $x; $x = 2 if $x; $x = 3 if $x; $x = 4 if $x; $x = 5 if $x;
BEGIN { my $x = 1 }
1;
__DATA__
data	with tab
