package Arg::Unpacking;
use strict;
use warnings;
sub ok1 { my ($self, $x) = @_; return $x; }
sub ok2 { my $self = shift; return $self; }
sub ok3 { my ($a) = @_; my ($b) = @_; return $a; }
sub bad1 { return $_[0]; }
sub bad2 { my $x = $_[0]; return $x; }
sub bad3 { my $x = 1; my ($y) = @_; return $y; }
sub bad4 { print @_; }
sub ok4 { if (@_ > 1) { return } my ($x) = @_; return $x; }
sub ok5 { return if @_ == 0; return 1; }
sub ok6 { my $self = shift; return $self->SUPER::new(@_); }
sub ok7 { my $self = shift; return $self->NEXT::new(@_); }
sub bad5 { my $self = shift; return $self->other(@_); }
sub bad6 { my $self = shift; return Other::thing(@_); }
sub ok8 { my $self = shift; return My::Delegate::thing(@_); }
sub ok9 { my $self = shift; return allowed_sub(@_); }
sub bad7 { my $cb = shift; return $cb->(@_); }
sub bad8 { my $h = shift; return $h->{cb}->(@_); }
sub ok10 { my $n = @_; return $n; }
sub bad9 { my $n = scalar @_; return $n; }
sub ok11 { my @copy = @_; my $s = sub { return $_[0] }; return $s; }
sub ok12 { my ($x) = @_; sub inner { return $_[0] } return $x; }
sub ok13 { print $$_[0] for 1; return; }
sub ok14 { print @$_[0, 1] for [1, 2]; return; }
sub bad10 { print @$_[0, 1]; return; }
sub ok15 { }
sub forward;
sub bad11 { my $x = @_ ? $_[0] : 1; return $x; }
sub ok16 { unless (@_) { return } return 1; }
sub bad12 { for my $a (@_) { print $a } return; }
sub ok17 { my $x = $_; return $x; }
sub bad13 { my ($x, $y) = @_[0, 1]; return $x; }
sub bad14 { my $x = $_[0]; my $y = $_[1]; return $x; }
sub ok18 { my $self = shift; my (%args) = @_; return \%args; }
sub bad15 { my @a = (@_); return @a; }
sub ok19 { return 1 if !@_; return 2; }
sub bad16 { my $s = sub :lvalue ($) { $_[0] }; return $_[1]; }
sub short { $_[0] }
1;
