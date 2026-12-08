use strict;
use warnings;
sub quick {
    open my $fh, '<', 'x' or die;
    my $l = <$fh>;
    close $fh;
    return $l;
}
sub slow {
    open my $fh, '<', 'x' or die;
    my $a = 1;
    my $b = 2;
    my $c = 3;
    my $d = 4;
    my $e = 5;
    my $f = 6;
    my $g = 7;
    my $h = 8;
    my $i = 9;
    my $j = 10;
    close $fh;
}
sub never { open(my $fh, '<', 'x'); my $l = <$fh>; }
sub returns { open(my $fh, '<', 'x') or return; my @l = <$fh>; return @l; }
sub method { open(my $fh, '<', 'x'); $fh->close; }
sub method2 { open(my $fh, '<', 'x'); $fh->close(); }
sub other { open(my $fh, '<', 'x'); my $o; close $o; }
sub bare { open(FH, '<', 'x'); close(FH); }
sub bare2 { open FH, '<', 'x'; close *FH; }
sub glob1 { open(*FH, '<', 'x'); close FH; }
sub bare3 { open(FH, '<', 'x'); close(OTHER); }
sub std { open(STDOUT, '>', 'x'); open(*STDERR, '>', 'y'); open STDIN, '<', 'z'; }
sub nonlocal { my $fh; open($fh, '<', 'x'); close($fh); }
sub nonlocal2 { my $fh; open($fh, '<', 'x'); }
sub block { open({$_[0]}, '<', 'x'); close $_[0]; }
sub block2 { my $fh; open({$fh}, '<', 'x'); close($fh); }
sub onearg { open(FH); }
sub hash { my %h; open($h{fh}, '<', 'x'); close($h{fh}); }
sub core { CORE::open(my $fh, '<', 'x'); CORE::close($fh); }
sub nested { open(my $fh, '<', 'x'); my $s = sub { close $fh }; }
sub inner { if (1) { open(my $fh, '<', 'x'); } close(my $fh); }
sub lower { open(fh, '<', 'x'); }
$_[0]->open(1, 2);
open(my $top, '<', 'x') or die;
my %h = (open => 1, 2);
close $top;
