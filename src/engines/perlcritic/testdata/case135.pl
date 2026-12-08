package Exports::Default;
use strict;
use warnings;
use Exporter;
our @ISA = qw(Exporter);
our @EXPORT_OK = qw(a);
our %EXPORT_TAGS = (all => [qw(a)]);
our @EXPORT = qw(b c);
1;
