#!/usr/bin/perl
# ProhibitUnusedCapture.
use strict;
use warnings;

my $s = 'key=value';
if ( $s =~ m/(\w+)=(\w+)/ ) { print "$1 and $2\n" }
if ( $s =~ m/(\w+)=(\w+)/ ) { print "$1 only\n" }
if ( $s =~ m/(\w+)=/ ) { print "unused\n" }
my ( $k, $v ) = $s =~ m/(\w+)=(\w+)/;
my ($only) = $s =~ m/(\w+)=(\w+)/;
my @all = $s =~ m/(\w+)=(\w+)/;
my %h = $s =~ m/(\w+)=(\w+)/g;
() = $s =~ m/(\w+)/;
$s =~ m/(\w+)/ and print $1;
$s =~ m/(\w+)/ || $s =~ m/(\d+)/;
print $1 if $s =~ m/(\w+)/ || $s =~ m/(\d+)/;
if ( $s !~ m/(\w+)/ ) { print "no match\n" } else { print $1 }
if ( $s =~ m/(?<key>\w+)=(?<value>\w+)/ ) { print $+{key}, $+{value} }
if ( $s =~ m/(?<key>\w+)=(?<value>\w+)/ ) { print $+{key} }
if ( $s =~ m/(?<key>\w+)/ ) { my %copy = %+; }
if ( $s =~ m/(\w+)=(\w+)/ ) { print "@-" }
if ( $s =~ m/(\w+)=(\w+)/ ) { print $-[1], $+[2] }
if ( $s =~ m/(\w+)=(\w+)/ ) { print ${^CAPTURE}[0], ${^CAPTURE}[1] }
if ( $s =~ m/(\w)\1/ ) { print "doubled\n" }
if ( $s =~ m/(\w)(\w)\g{-1}\g1/ ) { print "backrefs\n" }
if ( $s =~ m/(?<c>\w)\k<c>/ ) { print "named backref\n" }
( my $t = $s ) =~ s/(\w+)=(\w+)/$2=$1/;
( my $u = $s ) =~ s/(\w+)=(\w+)/$2/;
( my $w = $s ) =~ s/(\w+)/uc($1)/e;
while ( $s =~ m/(\w)/g ) { print $1 }
for my $x ( $s =~ m/(\w)/g ) { print $x }
foo( $s =~ m/(\w+)/ );
my $r = [ $s =~ m/(\w+)/ ];
my @list = map { m/(\w)/ } 'a', 'b';
my @parts = split m/(,)/, $s;
if ( $s =~ m/(\w+)/ ) { print "text $1 in a string\n" }
if ( $s =~ m/(\w+)/ ) { print <<"END" }
heredoc $1
END
if ( $s =~ m/(\w+)/ ) { print <<'END' }
heredoc $1 single
END
if ( $s =~ m/(\w+)=(\w+)/ ) { print qq{$1 $2} }
if ( $s =~ m/(\w+)(?{ print $1 })/ ) { print "code\n" }
if ( $s =~ m/(\w+)/ ) { if ( $s =~ m/(\d+)/ ) { print $1 } }
sub foo { return @_ }
sub bar { my $y = shift; $y =~ m/(\w+)/; return $1 }
sub baz { my $y = shift; if ( $y =~ m/(\w+)/ ) { return } return }
