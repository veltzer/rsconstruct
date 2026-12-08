package fixtures;

import java.util.function.Function;

public class Parens {
	int x = (1);
	int y = (x + 1);
	String s = ("a string literal that is quite long");
	String t = ("short");
	boolean b = (true);
	Object n = (null);
	long l = (5L);
	double d = (1.5);
	float f = (2.5f);

	int m(int a) {
		int r;
		r = (a);
		r += (a * 2);
		r = (a) + (a);
		if ((a > 1)) {
			return (r);
		}
		Function<Integer, Integer> g = (v) -> v + 1;
		Function<Integer, Integer> h = (Integer v) -> v;
		Function<Integer, Integer> k = v -> (v);
		x = ((a));
		return (a + r);
	}

	@SuppressWarnings(value = ("x"))
	void ann() {
		String block = ("""
			text block content
			that goes on and on and on
			""");
	}
}
