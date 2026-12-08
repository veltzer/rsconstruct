package fixtures;

import java.io.Closeable;

class Helper {
    int a, b;
    int c; int d;
    int e,
        f;
    int[] g = {1}, h;

    @Override
    protected Object clone() {
        return this;
    }

    Object clone(int deep) {
        return this;
    }

    protected void finalize() {
    }

    void finalize(int x) {
    }

    int inner(int x, String s) {
        int y;
        int z = y = x;
        if ((y = x) > 0) {
            z += (y -= 1);
        }
        if (x > 0) y = 2;
        else y = 3;
        while ((y = next(y)) != 0 && y < 9) {
            z++;
        }
        while ((y = next(y)) + 1 != 0) {
            z++;
        }
        do y = 4; while (y < 3);
        for (int i = 0, j = 1; i < j; i += 1, j = i) {
            z = i;
        }
        for (int i = 0; i < 2; i++) z = i;
        Runnable r = () -> y2 = 5;
        int[] arr = new int[] {y = 6};
        boolean flag = (y = 7) == 7;
        call(y = 8);
        return y = z;
    }

    int y2;

    int next(int v) {
        return v - 1;
    }

    void call(int v) {
        switch (v) {
            case 1:
                break;
        }
        switch (v) {
            case 1:
                break;
            default:
                break;
        }
        switch (v) {
        }
        switch (v) {
            case 2 -> call(1);
        }
        int w = switch (v) {
            case 1 -> 2;
            default -> 3;
        };
        try (Closeable res = null; Closeable res2 = null) {
            w = 1;
        } catch (Exception e) {
            w = 2;
        }
    }
}

public class Design {
    int one; int two; int three;

    class InnerException extends Exception {
        int code;
        final int fixed = 1;
        static int count;

        class Nested {
            int free;
        }

        void method() {
            int local;
        }
    }

    class MyError extends java.lang.Error {
        private String text;
    }

    class NotNamedSo extends Exception {
        int ignored;
    }

    class LonelyException {
        int ignored;
    }

    class GenericException<T> extends RuntimeException {
        T payload;
    }
}

interface Extra {
    int K = 1, L = 2;
}

enum Colour { RED, GREEN }

@interface Marker {
    int value() default 0;
}
