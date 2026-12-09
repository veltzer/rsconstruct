#!/usr/bin/perl
# ProhibitUnusedPrivateSubroutines.
package Thing;
use strict;
use warnings;
use overload '""' => '_stringify', 'eq' => _equals;

sub new { my $class = shift; return bless {}, $class }
sub _never_called { return 1 }
sub _called { return 2 }
sub _method { return 3 }
sub _referenced { return 4 }
sub _ampersand { return 5 }
sub _goto_target { return 6 }
sub _in_regex { return 7 }
sub _stringify { return 'thing' }
sub _equals { return 1 }
sub _recursive { my $n = shift; return $n ? _recursive( $n - 1 ) : 0 }
sub _keep_me { return 8 }
sub _build_thing { return 9 }
sub _Upper { return 10 }
sub Other::_elsewhere { return 11 }
sub _forward;
sub public {
    my $self = shift;
    my $x = _called();
    $self->_method();
    my $r = \&_referenced;
    &_ampersand();
    ( my $s = 'a' ) =~ s/a/_in_regex()/e;
    return $x;
}
sub jumper { goto &_goto_target }
1;
