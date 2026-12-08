use strict;
use warnings;
use 5.004;
use Fatal::Exception 'X', 'open';
open my $fh, '<', 'covered';
my $ref = \shift;
substr($x, 0, 1) = 'y';
