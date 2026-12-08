package Exports::Ok;
use strict;
use Exporter 'import';
our @EXPORT_OK = qw(a);
my @EXPORT = qw(b);
use vars qw(@EXPORT_OK);
our $EXPORT = 1;
1;
