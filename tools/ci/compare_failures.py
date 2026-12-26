"""Fail closed when Cargo's exit or complete test results cannot be accounted for.

Usage: compare_failures.py TEST_LOG KNOWN_FAILURES OUT_FILE CARGO_EXIT_FILE EXPECTED_TARGETS_FILE

Baselines are reviewed target-qualified names (e.g. tests/foo.rs::case),
not automatically accepted first-run failures. Missing baseline means none
are known. Keep diagnostics and list actual failures on every completed run.
"""
import re
import sys
from pathlib import Path


TARGET = re.compile(r"^\s*Running\s+(?:unittests\s+)?(\S+\.rs)\s+\(", re.M)

def parse(log: str) -> tuple[set[str], int, int, list[str]]:
    """Parse actual libtest outcomes, not Cargo's final target summary."""
    # CI disables colors, but retained logs from local terminals can have ANSI.
    log = re.sub(r"\x1b\[[0-?]*[ -/]*[@-~]", "", log)
    target = None
    failed: set[str] = set()
    outcomes = passed = counted = reported_failures = 0
    errors = []
    for line in log.splitlines():
        m = TARGET.match(line)
        if m:
            if target is not None:
                errors.append(f"target {target} has no test result")
            target = m.group(1).replace("\\", "/")
            counted = 0
            continue
        m = re.match(r"^test\s+(.+?)\s+\.\.\. FAILED\s*$", line)
        if m:
            if target is None:
                errors.append(f"failure without target: {m.group(1)}")
            else:
                failed.add(f"{target}::{m.group(1)}")
            counted += 1
            continue
        m = re.match(r"^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed;", line)
        if m:
            n_pass, n_fail = int(m.group(2)), int(m.group(3))
            if target is None:
                errors.append("test result without a target")
            if counted != n_fail or ((m.group(1) == "ok") != (n_fail == 0)):
                errors.append(f"{target}: reported {n_fail} failed, parsed {counted}")
            outcomes += 1
            passed += n_pass
            reported_failures += n_fail
            counted = 0
            target = None
    if target is not None:
        errors.append(f"target {target} has no test result")
    if outcomes == 0 or passed + reported_failures == 0:
        errors.append("no actual executed tests in complete target results")
    if len(failed) != reported_failures:
        errors.append(f"unique failed tests {len(failed)} != reported {reported_failures}")
    for line in log.splitlines():
        if (re.search(r"^error: could not compile\b", line)
                or "process didn't exit successfully" in line
                or "error: failed to run custom build command" in line
                or "error: linking with" in line):
            errors.append(line.strip())
    return failed, passed, reported_failures, errors


def compare(log: str, known: set[str], cargo_exit: int, baseline_exists: bool, expected_targets: set[str] | None = None) -> tuple[int, set[str], list[str]]:
    now, passed, reported, errors = parse(log)
    messages = [f"{passed} passed, {reported} reported failed, Cargo exit {cargo_exit}"]
    if expected_targets is not None:
        ran = {m.group(1).replace("\\", "/") for m in TARGET.finditer(log)}
        missing = sorted(expected_targets - ran)
        unexpected = sorted(ran - expected_targets)
        if missing:
            errors.append("requested targets never started: " + ", ".join(missing))
        if unexpected:
            errors.append("unexpected test targets: " + ", ".join(unexpected))
    if not baseline_exists:
        messages.append("No reviewed known-failure baseline; any failed test is novel.")
    if cargo_exit == 0 and reported != 0:
        errors.append("Cargo exited successfully despite failed tests")
    if cargo_exit != 0 and (cargo_exit != 101 or reported == 0):
        errors.append("Cargo failure is not accounted for by ordinary libtest failures")
    novel, fixed = sorted(now - known), sorted(known - now)
    if fixed:
        messages.append(f"{len(fixed)} known failure(s) no longer listed; review before removing:\n  " + "\n  ".join(fixed))
    if novel:
        messages.append(f"{len(novel)} NEW failure(s):\n  " + "\n  ".join(novel))
    if errors:
        messages.append("INCOMPLETE/INCONSISTENT TEST RUN:\n  " + "\n  ".join(errors))
    if not novel and not errors:
        messages.append("No new failures; Cargo exit accounted for.")
    return int(bool(novel or errors)), now, messages


def main() -> int:
    if len(sys.argv) != 6:
        print(__doc__, file=sys.stderr)
        return 2
    log_path, known_path, out_path, exit_path, targets_path = map(Path, sys.argv[1:])
    try:
        log = log_path.read_text(encoding="utf-8", errors="replace")
        # Always retain observed results, even if exit-status retrieval fails.
        now, _, _, _ = parse(log)
        out_path.write_text("".join(f"{t}\n" for t in sorted(now)), encoding="utf-8")
        baseline_exists = known_path.is_file()
        known = {x.strip() for x in known_path.read_text(encoding="utf-8").splitlines()
                 if x.strip() and not x.lstrip().startswith("#")} if baseline_exists else set()
        cargo_exit = int(exit_path.read_text().strip())
        if not 0 <= cargo_exit <= 255:
            raise ValueError(f"invalid Cargo exit status {cargo_exit}")
        expected_targets = {line.strip() for line in targets_path.read_text().splitlines() if line.strip()}
        if not expected_targets:
            raise ValueError("empty requested target manifest")
        result, _, messages = compare(log, known, cargo_exit, baseline_exists, expected_targets)
        print("\n".join(messages))
        return result
    except (OSError, ValueError) as exc:
        print(f"CI outcome unavailable: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
