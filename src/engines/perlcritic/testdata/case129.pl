use strict;
use warnings;
sub short {
    no strict 'refs';
    my $a = 1;
    my $b = 2;
    return $a;
}
sub long {
    no strict;
    my $a = 1;
    my $b = 2;
    my $c = 3;
    my $d = 4;
    return $a;
}
sub restored {
    no strict 'vars';
    my $a = 1;
    use strict;
    my $b = 2;
    my $c = 3;
    my $d = 4;
    my $e = 5;
    return;
}
sub exactly {
    no strict;
    my $a = 1;
    my $b = 2;
    my $c = 3;
}
sub five {
    no strict qw(refs);
    my $a = 1;
    my $b = 2;
    my $c = 3;
    my $d = 4;
    my $e = 5;
    my $f = 6;
}
no warnings;
no strict;
my $a = 1; my $b = 2; my $c = 3; use warnings; my $d = 4; my $e = 5;
