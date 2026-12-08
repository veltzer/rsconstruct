package First;
use strict;
sub one { return 1 }
package Second;
sub two { return 2 }
package Third::Deep;
{ package Inner; sub three { 3 } }
package main;
1;
