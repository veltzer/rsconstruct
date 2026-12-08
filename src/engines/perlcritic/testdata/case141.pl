package Final::Return;
use strict;
use warnings;
use Carp;
sub ok1 { return 1 }
sub ok2 { my $x = shift; return $x; }
sub bad1 { my $x = shift; $x + 1 }
sub bad2 { print "x"; }
sub empty { }
sub forward;
sub ok3 { die "x" }
sub ok4 { croak 'x'; }
sub ok5 { Carp::confess('x') }
sub ok6 { exit 1 }
sub ok7 { goto &ok1 }
sub ok8 { if ($_[0]) { return 1 } else { return 2 } }
sub bad3 { if ($_[0]) { return 1 } }
sub bad4 { if ($_[0]) { return 1 } else { print "x" } }
sub ok9 { unless ($_[0]) { return 1 } elsif ($_[1]) { die } else { exit } }
sub bad5 { return 1 if $_[0]; }
sub bad6 { for (1) { return 1 } }
sub bad7 { while (1) { return 1 } }
sub ok10 { $_[0]->throw; }
sub bad8 { $_[0]->fatal('x'); }
sub ok11 { my_die('x'); }
sub bad9 { my_die 'x' if 1; }
sub ok12 { ... }
sub bad10 { if ($_[0]) { } else { return } }
sub ok13 { if ($_[0]) { if ($_[1]) { return 1 } else { return 2 } } else { return 3 } }
sub bad11 { return 1; print "x"; }
sub ok14 { exec 'ls' }
sub bad12 { { return 1 } }
sub bad13 { eval { return 1 }; }
sub bad14 { do { return 1 } }
BEGIN { print "x" }
my $anon = sub { 1 };
sub ok15 { throw Error 'x'; }
sub bad15 { unless ($_[0]) { return } }
sub ok16 { if ($_[0]) { return } elsif ($_[1]) { return } else { return } }
1;
