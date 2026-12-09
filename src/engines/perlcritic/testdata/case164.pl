#!/usr/bin/perl
# ProhibitUnusedPrivateSubroutines, skipped for a module that is used.
package Skipped;
use strict;
use warnings;
use Moose;

sub _never_called { return 1 }
1;
