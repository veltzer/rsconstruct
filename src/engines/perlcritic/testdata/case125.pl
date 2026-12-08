use 5.010;
use strict;
use Carp;
use Allowed::One;
require Other;
my $outside = 1;
sub also_outside { return }
package Late;
my $inside = 2;
package Later;
1;
