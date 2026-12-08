package Com.example.naming_;

import java.util.List;
import java.util.function.BiFunction;
import java.util.function.Function;

public class Naming<t, Value> {
    public static final int okConstant = 1;
    private static final int OK_CONSTANT = 2;
    static final long serialVersionUID = 3L;
    protected static final String bad_constant = "x";
    public static int BadStatic;
    private static int goodStatic;
    public int Bad_member;
    protected int goodMember;
    int _package;
    private int mPrivate;
    public final int FinalMember = 4;

    interface Inner<x> {
        int lowerInInterface = 5;
        int UPPER_IN_INTERFACE = 6;
        void method(int Param);
    }

    @interface Note {
        String bad_value = "v";
    }

    enum colour { RED, green }

    class lower_class {
    }

    record point<q>(int x, int y) {
    }

    public <m> void Generic(int BadParam, final int okParam) {
        int Local = 1;
        final int FINAL_LOCAL = 2;
        final int finalLocal = 3;
        for (int I = 0; I < 2; I++) {
            Local += I;
        }
        for (String S : List.of("a")) {
            Local += S.length();
        }
        try {
            Local++;
        } catch (RuntimeException Bad) {
            Local--;
        } catch (Error e) {
            Local--;
        } catch (Exception exc) {
            Local--;
        }
        Function<String, Integer> f = Value -> Value.length();
        BiFunction<String, String, Integer> g = (A, b) -> A.length() + b.length();
        Function<String, Integer> h = (final String Typed) -> Typed.length();
        Object o = "text";
        if (o instanceof String Str) {
            Local += Str.length();
        }
        try (java.io.StringReader Reader = new java.io.StringReader("")) {
            Local++;
        } catch (java.io.IOException ignored) {
            Local--;
        }
    }

    @Override
    public String toString() {
        return "";
    }

    @Override
    public boolean equals(Object Other) {
        return super.equals(Other);
    }

    public int hashCode() {
        return 1;
    }

    private void Naming() {
    }

    protected void private_method(int a, int B) {
        Runnable r = new Runnable() {
            public void run() {
            }

            void Run() {
            }
        };
    }

    void receiver(Naming<t, Value> this, int ok) {
    }

    Object switchRule(int k) {
        return switch (k) {
            case 1 -> "one";
            default -> {
                int Inner = k;
                yield Inner;
            }
        };
    }
}
