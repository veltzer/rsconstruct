use strict;
my $fh;
select $fh;
select($fh);
select((select($fh), $| = 1)[0]);
select STDOUT;
select(STDERR);
select;
select();
select(undef, undef, undef, 0.25);
select $fh, undef, undef, 1;
my $old = select;
my $prev = select($fh);
Foo->select($fh);
my %h = (select => 1);
$h{select}++;
sub select { return }
&select($fh);
select($fh) or die;
