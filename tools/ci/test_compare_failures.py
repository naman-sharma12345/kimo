"""Pure deterministic tests of the CI accounting policy."""
import unittest
from compare_failures import compare, parse


def log(name="foo", ok=3, failures=(), reported=None):
    reported = len(failures) if reported is None else reported
    lines = [f"Running tests/{name}.rs (target/gate/deps/{name}-hash)",
             *(f"test {f} ... FAILED" for f in failures),
             f"test result: {'FAILED' if reported else 'ok'}. {ok} passed; {reported} failed; 0 ignored; 0 measured; 0 filtered out"]
    return "\r\n".join(lines) + "\r\n"


class GateTests(unittest.TestCase):
    def code(self, text, known=(), exit_code=0, baseline=True):
        return compare(text, set(known), exit_code, baseline)[0]

    def test_clean_without_baseline(self):
        self.assertEqual(self.code(log(), baseline=False), 0)

    def test_missing_baseline_cannot_bless_failure(self):
        self.assertEqual(self.code(log(failures=("old",)), exit_code=101, baseline=False), 1)

    def test_reviewed_known_only_and_novel_failure(self):
        known = ["tests/foo.rs::old"]
        self.assertEqual(self.code(log(failures=("old",)), known, 101), 0)
        self.assertEqual(self.code(log(failures=("old","new")), known, 101), 1)
        self.assertEqual(self.code(log("other", failures=("old",)), known, 101), 1)

    def test_nonzero_without_parseable_failures(self):
        self.assertEqual(self.code(log(), exit_code=101), 1)
        self.assertEqual(self.code("could not execute cargo", exit_code=127), 1)
        self.assertEqual(self.code("", exit_code=0), 1)

    def test_incomplete_target_and_mismatch(self):
        known = ["tests/foo.rs::old"]
        self.assertEqual(self.code(log(failures=("old",)) + "Running tests/bar.rs (target/gate/deps/bar-hash)\n",
                                   known, 101), 1)
        self.assertEqual(self.code(log(failures=("old",), reported=2), known, 101), 1)
        self.assertEqual(self.code(log(failures=("old",)), known, 0), 1)
        self.assertEqual(self.code(log(failures=("old",)), known, 137), 1)

    def test_compile_or_harness_crash_is_never_a_known_failure(self):
        known = ["tests/foo.rs::old"]
        src = log(failures=("old",))
        self.assertEqual(self.code(src + "error: could not compile kimo-core\n", known, 101), 1)
        self.assertEqual(self.code(src + "error: process didn't exit successfully (signal: 9)\n", known, 101), 1)

    def test_requested_targets_must_all_run(self):
        src = log(failures=("old",))
        known = {"tests/foo.rs::old"}
        self.assertEqual(compare(src, known, 101, True, {"tests/foo.rs"})[0], 0)
        self.assertEqual(compare(src, known, 101, True, {"tests/foo.rs","tests/bar.rs"})[0], 1)
        self.assertEqual(compare(src, known, 101, True, {"tests/bar.rs"})[0], 1)

    def test_two_targets_and_ansi(self):
        src = log(failures=("\x1b[31msame\x1b[0m",)) + log("bar", failures=("same",))
        failed, passed, reported, errors = parse(src)
        self.assertEqual(failed, {"tests/foo.rs::same", "tests/bar.rs::same"})
        self.assertEqual((passed,reported,errors), (6,2,[]))
        self.assertEqual(self.code(src, failed, 101), 0)


if __name__ == "__main__":
    unittest.main()
