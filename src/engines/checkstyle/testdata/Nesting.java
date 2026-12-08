import java.io.StringReader;
import java.util.ArrayList;
import java.util.List;

public class Nesting {
    private final List<String> list = new ArrayList<String>() {
        {
            add("a");
            add("b");
        }
    };

    private final List<String> other = new ArrayList<String>() {
        {
            add("c");
        }

        @Override
        public String toString() {
            return "other";
        }
    };

    private final Object empty = new Object() {
        ;
        {
            hashCode();
        }
    };

    void loops(int[][][] cube) {
        for (int[][] plane : cube) {
            for (int[] row : plane) {
                for (int cell : row) {
                    for (int i = 0; i < cell; i++) {
                        cell--;
                    }
                }
            }
        }
    }

    int ifs(int a, int b, int c) {
        if (a > 0) {
            if (b > 0) {
                if (c > 0) {
                    return 1;
                } else if (c < 0) {
                    if (a > b) {
                        return 2;
                    }
                } else {
                    if (b > c) {
                        return 3;
                    }
                }
            }
        }
        return 0;
    }

    void tries() throws Exception {
        try {
            try {
                try {
                    hashCode();
                } finally {
                    try {
                        toString();
                    } catch (RuntimeException e) {
                        e.printStackTrace();
                    }
                }
            } catch (RuntimeException e) {
                e.printStackTrace();
            }
        } finally {
            hashCode();
        }
        try (StringReader r = new StringReader("a");) {
            r.read();
        }
        try (StringReader r = new StringReader("a");
             StringReader s = new StringReader("b");
        ) {
            r.read();
        }
    }

    void blocks(int k) {
        {
            k++;
        }
        switch (k) {
            case 1: {
                k++;
                break;
            }
            case 2:
                {
                    k--;
                }
                k++;
                break;
            default:
                {
                    k = 0;
                }
        }
        synchronized (this) {
            {
                k++;
            }
        }
    }
}
