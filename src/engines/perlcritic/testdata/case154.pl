use strict;
use warnings;
use autodie;
open my $fh, '<', 'covered';
my $line = join ',', , <$fh>;
my @all = join(',', (<$fh>));
