package fixtures;

import java.io.IOException;

public class Catches {
	@SuppressWarnings("checkstyle:IllegalCatch")
	void suppressedByCheckName() {
		try {
			run();
		} catch (Exception e) {
			report(e);
		}
	}

	@SuppressWarnings({"unchecked", "illegalcatch"})
	void suppressedByAlias() {
		try {
			run();
		} catch (RuntimeException | Error e) {
			report(e);
		}
	}

	@java.lang.SuppressWarnings(value = "all")
	void suppressedByAll() {
		try {
			run();
		} catch (Throwable t) {
			report(t);
		}
	}

	@SuppressWarnings(value = {"IllegalCatch", "x"})
	int field = (1);

	void notSuppressed() {
		try {
			run();
		} catch (java.lang.Exception e) {
			report(e);
		} catch (IOException | java.lang.RuntimeException | Error e) {
			report(e);
		}
		try {
			run();
		} catch (final Throwable t) {
			report(t);
		}
	}

	@SuppressWarnings("UnnecessaryParentheses")
	int parens() {
		return (field);
	}

	@SuppressWarnings
	void bare() {
		try { run(); } catch (Exception e) { report(e); }
	}

	@SuppressWarnings()
	void empty() {
		try { run(); } catch (Exception e) { report(e); }
	}

	@SuppressWarnings(Names.CATCH)
	void constant() {
		try { run(); } catch (Exception e) { report(e); }
	}

	@SuppressWarnings("NewlineAtEndOfFile")
	void notTheFileEnd() {
	}

	void run() throws IOException {
	}

	void report(Throwable t) {
	}

	static class Names {
		static final String CATCH = "IllegalCatch";
	}

	@SuppressWarnings("catchid")
	void byModuleId() {
		try { run(); } catch (Error e) { report(e); }
	}

	void last(@SuppressWarnings("IllegalCatch") Object o) {
		try { run(); } catch (Exception e) { report(e); }
	}
}
