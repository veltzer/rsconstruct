use strict;
use warnings;
use Carp qw(croak confess);
sub a { return 1; my $dead = 2; print $dead; }
sub b { die "x"; print "dead"; }
sub c { exit; print "dead"; our $ok; use Foo; require Bar; sub inner { 1 } }
sub d { croak 'x'; LABEL: print "reachable"; print "also"; }
sub e { confess('x'); my $dead; }
sub f { return 1 if $_[0]; print "live"; }
sub g { die "x" unless $_[0]; print "live"; }
sub h { $_[0] or die "x"; print "live"; }
sub i { open(my $fh, '<', 'x') || die "x"; print "live"; }
sub j { for (1) { next; print "dead"; } }
sub k { while (1) { last; print "dead"; redo; print "deader"; } }
sub l { goto &a; print "dead"; }
sub m { my %h = (die => 1, exit => 2); $h{die}; print "live"; return; }
sub n { $_[0]->die; print "live"; $_[0] ? exit : 1; print "live"; }
sub o { return; package Skipped; my $dead = 1; }
sub p { die "x"; }
sub q { return wantarray ? 1 : 2; print "live"; }
sub r { return 1 for 1; print "live"; }
exit 0;
print "dead";
__END__
dead too
