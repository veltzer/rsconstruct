use strict;
use warnings;
use English;
use English qw(-no_match_vars);
use English qw($MATCH);
use English qw( $PREMATCH $POSTMATCH );
use English '$ERRNO';
use English ;
no English qw($MATCH);
use Other qw($MATCH);
my $s = 'abc';
if ($s =~ /b/) {
    print $`, $&, $';
    print $MATCH, $PREMATCH, $POSTMATCH;
    print "$& $MATCH";
    print $1, $+, ${^MATCH}, ${^PREMATCH};
}
my %h = ('$&' => 1);
my $MATCH2 = 1;
my @MATCH = (1);
