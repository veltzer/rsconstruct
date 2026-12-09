#!/usr/bin/perl
# RequireExtendedFormatting and ProhibitComplexRegexes.
use strict;
use warnings;

my $text = 'hello world';
if ( $text =~ m/hello/ ) { print "short and plain\n" }
if ( $text =~ m/h.l+o/ ) { print "short with metacharacters\n" }
if ( $text =~ m/ h . l+ o /x ) { print "extended\n" }
if ( $text =~ m/ h . l+ o /xx ) { print "double extended\n" }
my $qr = qr/(?x) a b c/;
my $qr2 = qr{a|b|c}ms;
( my $copy = $text ) =~ s/o/0/g;
$copy =~ s{ (\w+) \s+ (\w+) }{$2 $1}x;
my $long = qr/^(?:[a-z0-9!#$%&'*+\/=?^_`{|}~-]+(?:\.[a-z0-9!#$%&'*+\/=?^_`{|}~-]+)*)@(?:[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.)+[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$/;
my $long_x = qr/
    ^ (?: [a-z0-9]+ ) # a comment that is long enough to push the length over the limit
    @ (?: [a-z0-9]+ \. )+ [a-z]+ $
/x;
my $variable_with_a_long_name = 'x';
my $interp = qr/$variable_with_a_long_name$variable_with_a_long_name$variable_with_a_long_name$variable_with_a_long_name$variable_with_a_long_name/;
my $props = qr/\p{IsAlphabetic}\p{IsAlphabetic}\p{IsAlphabetic}\p{IsAlphabetic}\p{IsAlphabetic}\p{IsAlphabetic}/;
my $broken = qr/(unclosed[/;
{
    use re '/x';
    if ( $text =~ m/h e l l o w o r l d . +/ ) { print "x from use re\n" }
    {
        no re '/x';
        if ( $text =~ m/h.l+o/ ) { print "x taken away\n" }
    }
}
if ( $text =~ m/h.l+o/ ) { print "out of scope\n" }
use re qw(/xms);
if ( $text =~ m/a.b/ ) { print "after use re qw\n" }
if ( $text =~ /\d{3}-\d{4}/ ) { print "phone\n" }
my @words = split /,/, $text;
my $tr = ( $copy =~ tr/a-z/A-Z/ );
my $empty = qr//;
my $odd = m{\Q$text\E};
