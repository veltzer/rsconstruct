package fixtures.finals;

public class Finals {
    private Finals() {
    }

    static class Open {
        private Open() {
        }
        Open(int x) {
        }
    }

    static class Hidden {
        private Hidden() {
        };
    };

    static final class Done {
        private Done() {
        }
    }

    abstract static class Shape {
        private Shape() {
        }
    }

    static class Parent {
        private Parent() {
        }
        class Child extends Parent {
        }
    }

    static class Qualified {
        private Qualified() {
        }
        class Sub extends fixtures.finals.Finals.Qualified {
        }
    }

    static class Generic<T> {
        private Generic() {
        }
        class Sub extends Generic<String> {
        }
    }

    interface Holder {
        class InInterface {
            private InInterface() {
            }
        }
    }

    enum Kind {
        ONE, TWO;;
        private Kind() {
        }
        class InEnum {
            private InEnum() {
            }
        }
    }

    enum Bare {
        ;
        int field;;
    }

    enum Plain { A, B; }

    Object anonymous = new Object() {
        ;
        int v;;
        class Local {
            private Local() {
            }
        };
    };

    class Members {
        ;
        int one;;
        void two() {
        };
        Members() {
        };
        static {
        };
        {
        };
        interface Nested {
        };
        @interface Note {
            int value();;
        };
    }

    void method() {
        class LocalType {
        };
        int local;;
    }
}
