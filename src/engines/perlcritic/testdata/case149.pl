use strict;
use warnings;
use autodie qw(:file);
open my $fh, '<', 'covered';
close $fh;
opendir my $dh, '.';
