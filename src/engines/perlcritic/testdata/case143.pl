package Given::When;
use strict;
use warnings;
use feature 'switch';
sub ok1 { given ($_[0]) { when (1) { return 1 } default { return 2 } } }
sub bad1 { given ($_[0]) { when (1) { return 1 } } }
sub bad2 { given ($_[0]) { when (1) { print 1 } default { return 2 } } }
sub ok2 { given ($_[0]) { return 1 when 1; default { die } } }
sub bad3 { given ($_[0]) { print 1 when 1; default { return } } }
sub bad4 { given ($_[0]) { my $x = 1; default { return } } }
1;
