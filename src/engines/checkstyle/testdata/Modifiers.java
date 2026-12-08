package fixtures.modifiers;

public final class Modifiers {
    static public int a;
    final static int B = 1;
    private static final int C = 2;
    volatile transient int d;
    public @Deprecated int e;
    @Deprecated public int f;
    public @Deprecated void g() {
    }
    public @Deprecated int h() {
        return 1;
    }
    public @SuppressWarnings("x") Modifiers(final @Deprecated int p, @Deprecated final int q) {
    }
    synchronized static void i() {
    }
    static @java.lang.Deprecated class Inner {
    }
    abstract static class Base {
        native public void j();
        public abstract @Deprecated void k();
    }
    interface Api {
        default public void m() {
        }
        static strictfp final int n() {
            return 1;
        }
    }
    @Deprecated @SuppressWarnings("y") private static @Deprecated final int o = 3;
    private private int twice;
};
