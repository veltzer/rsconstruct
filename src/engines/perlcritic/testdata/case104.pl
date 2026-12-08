use strict;
BEGIN: for my $i (1 .. 3) { next BEGIN; }
END: while (1) { last END; }
INIT : foreach my $j (1) { }
CHECK:
for my $k (1) { }
UNITCHECK: { 1; }
OK: for my $l (1) { last OK; }
begin: for my $m (1) { }
BEGIN { print "x"; }
END { print "y"; }
INIT { 1 }
CHECK { 1 }
UNITCHECK { 1 }
BEGINS: { 1; }
my %h = (BEGIN => 1);
my $v = $h{END};
