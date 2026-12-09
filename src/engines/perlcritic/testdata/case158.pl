#!/usr/bin/perl
# Severity 3: ProhibitCaptureWithoutTest.
use strict;
use warnings;

my $s = 'abc';
$s =~ m/(b)/;
print $1;
if ($s =~ m/(c)/) { print $1 }
print $1 if $s =~ m/(a)/;
$s =~ m/(a)/ && print $1;
$s =~ m/(a)/ or die 'no';
print $2;
$s =~ m/(a)/ or return;
print $1;
next unless $s =~ m/(x)/;
print $1;
die 'no' unless $s =~ m/(y)/;
print $1;
$s =~ s/(a)/b/ || croak('x');
print $1;
$s =~ m/(z)/ or $log->fatal('x');
print $1;
$s =~ m/(z)/ or Carp->confess('x');
print $1;
$s =~ m/(q)/ or goto &other;
print $1;
$s =~ m/(q)/ or goto LATER;
print $1;
LATER: print $1;
$s =~ m/(r)/ or goto EARLIER;
EARLIER: print $1;
{ $s =~ m/(w)/ } print $1;
print $0, $10, $1;
my $t = $s =~ m/(a)/ ? $1 : 0;
while ($s =~ m/(a)/g) { print $1 }
for (1) { print $1 }
print( ($s =~ m/(a)/) && $1 );
1;
