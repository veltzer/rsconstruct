#!/usr/bin/perl
# ProhibitUnusedCapture with English and the global match.
use strict;
use warnings;
use English qw(-no_match_vars);

my $s = 'a1b2';
if ( $s =~ m/(\w)(\d)/ ) { print $LAST_PAREN_MATCH }
if ( $s =~ m/(\w)(\d)/ ) { print "@LAST_MATCH_START" }
if ( $s =~ m/(?<n>\w)/ ) { print $LAST_PAREN_MATCH{n} }
my @pairs = $s =~ m/(\w)(\d)/g;
my $count = () = $s =~ m/(\w)/g;
if ( $s =~ m/(\w)/g ) { print $1 }
print "$1\n" while $s =~ m/(\d)/g;
