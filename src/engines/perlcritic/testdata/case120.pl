#!/usr/bin/perl
my $before = 1;
our $also;
sub early { return 1 }
use strict;
{
    use warnings;
    $before++;
}
use warnings;
my $after = 2;
__END__
my $never = 3;
