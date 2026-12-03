#!/bin/sh
# Usage: tools/esctest/run.sh <upstream esctest dir (the inner esctest/ folder)> <work dir>
# Builds the host, prepares a patched private esctest copy, runs it, prints a summary.
set -e
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
cargo build --manifest-path "$root/Cargo.toml" -p vt520-testhost
python -I "$here/prepare.py" "$1" "$2/esctest"
export PYTHONIOENCODING=utf-8:replace
export VT520_HOST="$root/target/debug/vt520-testhost.exe"
[ -f "$VT520_HOST" ] || export VT520_HOST="$root/target/debug/vt520-testhost"
cd "$2/esctest"
python esctest.py --expected-terminal=vt520 --timeout=0.3 --logfile="$2/esctest.log" > "$2/esctest.out" 2>&1 || true
grep -a -E '^\*\*\* [0-9]' "$2/esctest.out" || tail -5 "$2/esctest.out"
python -I "$here/summarize.py" "$2/esctest.out" > "$2/failures.txt" || true
echo "details: $2/failures.txt"
