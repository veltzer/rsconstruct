package No::Warnings::Here;
my $x = 1;
use strict;
no warnings;
no warnings 'once';
no warnings qw(once redefine);
no warnings 'experimental::signatures', "void";
no warnings ('uninitialized');
{
    no warnings qw(  recursion  );
    $x++;
}
no strict;
use warnings;
no warnings::register;
print $x;
1;
