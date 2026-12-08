package fixtures.blocks;

import java.io.IOException;

public class Blocks {
    static {
    }

    {
    }

    static { int filled = 1; }

    void empty(int x) throws IOException, RuntimeException, java.lang.Error {
        if (x > 0) {
        } else {
        }
        if (x > 1) {
            // only a comment
        } else if (x > 2) {
            x++;
        } else { }
        while (x > 3) {
        }
        do {
        } while (x > 4);
        for (int i = 0; i < x; i++) {

        }
        for (;;);
        switch (x) {
        }
        switch (x) {
            case 1:
                break;
        }
        synchronized (this) {
        }
        synchronized (this) { /* text */ }
        try {
        } catch (IllegalStateException e) {
        } catch (IllegalArgumentException expected) {
            // expected
        } catch (ArithmeticException ignore) {
            /* a block comment */
        } catch (ClassCastException e) {
            /*

             spread out */
        } catch (NullPointerException e) {
            /**/
        } catch (RuntimeException e) {
            x++;
        } catch (Exception e) { //
        } catch (Error e) { /*
        */ } finally {
        }
        try {
            x++;
        } catch (Exception | Error both) {}
    }

    @Override
    public String toString() throws Throwable {
        return "";
    }

    @java.lang.Override
    public int hashCode() throws Error {
        return 1;
    }

    protected void finalize() throws Throwable {
    }

    Blocks() throws Throwable, IOException {
    }

    void other() throws java.lang.Throwable, NullPointerException {
    }
}
