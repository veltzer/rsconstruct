#!/usr/bin/perl
# ProhibitUnusedVariables.
use strict;
use warnings;

my $unused;
my $used_once;
my $used = 1;
my ( $first, $second );
my @array;
my %hash;
my $in_string;
my $in_heredoc;
my $in_regex;
my $in_code;
my @in_index;
my $in_block;
my $in_braces;
our $package_var;
my $assigned = 'x';
print "value: $in_string\n";
print <<"END";
heredoc: $in_heredoc
END
print 'yes' if 'abc' =~ m/$in_regex/;
print 'code' if 'abc' =~ m/a(?{ $in_code })/;
print $#in_index;
print "@{[ $in_block ]}";
print "${in_braces}";
print $first;
$hash{key} = 1;
my $nested;
print qq{@{[ "$nested" ]}};
my $cmd;
my $out = `echo $cmd`;
my $no_interp;
print 'single $no_interp';
for my $loop ( 1 .. 2 ) { print 1 }
my ( $list_a, $list_b ) = ( 1, 2 );
my $sub_ref = sub { my $inner_unused; return };
