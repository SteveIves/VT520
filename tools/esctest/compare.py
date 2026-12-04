#!/usr/bin/env python3
"""Compare an esctest run with the expected failures in baseline.txt.

Usage:
    python compare.py <esctest.out> <baseline.txt>

Exit status: 0 when every failing test is in the baseline; 1 when a test fails that is not (a
regression, or a new test); 2 when the run did not complete (no summary line in the output).
A test that is in the baseline but passes now is reported, but does not fail the run: remove it
from baseline.txt so a later regression in it is caught.

baseline.txt has one test per line, `Class.test_name category`; blank lines and `#` lines are
ignored. The categories are explained at the top of that file.
"""
import re
import sys


def failures(path):
    text = open(path, encoding="utf-8", errors="replace").read()
    summary = re.search(r"^\*\*\* (\d+) tests passed, \d+ known bugs, (\d+) TESTS FAILED \*\*\*", text, re.M)
    if not summary:
        print("No esctest summary line in the output: the run did not finish.", file=sys.stderr)
        sys.exit(2)
    names = [b.split(" FAILED", 1)[0] for b in re.split(r"\n\*\*\* TEST ", text)[1:]]
    if len(names) != int(summary.group(2)):
        print(f"The summary says {summary.group(2)} failures but {len(names)} were found in the output.", file=sys.stderr)
        sys.exit(2)
    return set(names), int(summary.group(1))


def baseline(path):
    expected = {}
    for line in open(path, encoding="utf-8"):
        line = line.strip()
        if line and not line.startswith("#"):
            name, _, category = line.partition(" ")
            expected[name] = category.strip()
    return expected


def main():
    failed, passed = failures(sys.argv[1])
    expected = baseline(sys.argv[2])
    new = sorted(failed - expected.keys())
    fixed = sorted(expected.keys() - failed)
    print(f"{passed} passed, {len(failed)} failed; {len(expected)} failures expected.")
    if fixed:
        print(f"\n{len(fixed)} expected failure(s) now pass or are gone; remove them from the baseline:")
        for n in fixed:
            print(f"  {n}  ({expected[n]})")
    if new:
        print(f"\n{len(new)} UNEXPECTED failure(s):")
        for n in new:
            print(f"  {n}")
        sys.exit(1)
    print("\nNo unexpected failures.")


if __name__ == "__main__":
    main()
