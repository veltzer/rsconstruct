package fixtures;

public class Order {
	public int a;
	private static int b = 1;
	protected int c;
	public int d;
	int e = c + 1;
	private int f;
	public int g = f;

	Order() {
	}

	static final int H = 2;

	void method() {
		int local = 0;
	}

	Order(int x) {
	}

	private int i;

	static class Inner {
		private int p;
		public int q;
		static int r;

		Inner() {
		}
	}

	enum E {
		A, B;
		private int x;
		public int y;
	}

	Object anon = new Object() {
		int z;
		public static final int Z = 1;
	};

	record R(int a) {
		static int s;
		R {
		}
	}
}
