#!/bin/sh
# Every test of the app, in one go: sh tools/check.sh          only the windows: sh tools/check.sh e2e [part of a name]
# 1 unit tests (cargo test)   2 the core's bridge (node --test)   3 the whole app, clicked through (tests/e2e/*.txt)
cd "$(dirname "$0")/.." || exit 1; bad=0
if [ "$1" != e2e ]; then
  cargo test --features ui-driver 2>&1 | grep -E "^test result|FAILED|panicked|^error" ; [ "$(cargo test --features ui-driver >/dev/null 2>&1; echo $?)" = 0 ] || bad=1
  node --test tests/*.test.cjs 2>&1 | grep -E "^. (pass|fail)|not ok|✖"; [ "$(node --test tests/*.test.cjs >/dev/null 2>&1; echo $?)" = 0 ] || bad=1
fi
cargo build --features ui-driver 2>&1 | grep -E "^error" && exit 1
for f in tests/e2e/*"$2"*.txt; do
  n=$(basename "$f" .txt); H="$(pwd -W)/.preview-home/e2e"; rm -rf "$H" 2>/dev/null; mkdir -p "$H/tmp"
  if DISPATCH_NATIVE_HOME="$H" TEMP="$H/tmp" TMP="$H/tmp" timeout 150 python tools/drive.py "$f" > "shots/e2e-$n.log" 2>&1; then echo "ok    $n"; else bad=1; echo "FAIL  $n"; grep -E "FAIL|SHIFT|EXITED|panicked" "shots/e2e-$n.log" | head -5; fi
done
[ $bad = 0 ] && echo "All good" ; exit $bad
