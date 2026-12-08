public class Super implements Cloneable {
    private int value;

    @Override
    protected Object clone() throws CloneNotSupportedException {
        return new Super();
    }

    @Override
    protected void finalize() throws Throwable {
        value = 0;
    }

    static class Calls implements Cloneable {
        @Override
        public Calls clone() throws CloneNotSupportedException {
            return (Calls) super.clone();
        }

        @Override
        protected void finalize() throws Throwable {
            super.finalize();
        }
    }

    static class Refs {
        protected Object clone() throws CloneNotSupportedException {
            java.util.concurrent.Callable<Object> c = super::clone;
            return c;
        }

        public void finalize(int arg) {
        }

        protected native void finalize();

        public Object clone2() {
            return super.toString();
        }
    }

    static class Generic {
        protected Object clone() throws CloneNotSupportedException {
            return super.<Object>clone();
        }

        protected void finalize() throws Throwable {
            Runnable r = new Runnable() {
                public void run() {
                    try {
                        Generic.super.finalize();
                    } catch (Throwable t) {
                        t.printStackTrace();
                    }
                }
            };
            r.run();
        }
    }

    interface NoMethods {
        int CONSTANT = 1;
    }

    interface Marker {
    }

    interface Typed {
        void method();
    }
}
;
enum Colours {
    RED, GREEN;
}
enum Single {
    ONE;
    void method() {
    }
}
;
