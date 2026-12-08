use strict;
open my $fh, '<', 'x' or die;
for my $line (<$fh>) { print $line; }
foreach my $line (<STDIN>) { print $line; }
for (<$fh>) { print; }
foreach (<>) { print; }
for my $l (sort <$fh>) { print $l; }
for my $l (map { chomp; $_ } <$fh>) { print $l; }
for (my $i = 0; $i < 3; $i++) { my $x = <$fh>; }
while (my $l = <$fh>) { print $l; }
for my $l (@ARGV) { my $x = <$fh>; }
for my $l (1) { for my $m (<$fh>) { 1 } }
OUTER: for my $l (<$fh>, <STDIN>) { next OUTER; }
for my $g (<*.txt>) { print $g; }
print for <$fh>;
for my $q (readline $fh) { 1 }
foreach my $l (grep { /x/ } (<$fh>)) { 1 }
