#!/bin/sh
# Every test of the app, in one go: sh tools/check.sh          only the windows: sh tools/check.sh e2e [part of a name]
# 1 unit tests (cargo test)   2 the small windows, what was reported broken once, two computers on the network, an update from end to end, and the whole app, clicked through
cd "$(dirname "$0")/.." || exit 1; bad=0
if [ "$1" != e2e ]; then
  cargo test --features ui-driver 2>&1 | grep -E "^test result|FAILED|panicked|^error" ; [ "$(cargo test --features ui-driver >/dev/null 2>&1; echo $?)" = 0 ] || bad=1
fi
cargo build --features ui-driver 2>&1 | grep -E "^error" && exit 1
if [ -z "$2" ]; then if timeout 150 python tests/panels.py > shots/panels.log 2>&1; then echo "ok    small windows"; else bad=1; echo "FAIL  small windows"; grep FAIL shots/panels.log; fi; fi
if [ -z "$2" ]; then if timeout 400 python tests/reported.py > shots/reported.log 2>&1; then echo "ok    what was reported broken once"; else bad=1; echo "FAIL  what was reported broken once"; grep -E "^FAIL|      FAIL" shots/reported.log; fi; fi
if [ -z "$2" ]; then if timeout 280 python tests/two_computers.py > shots/two.log 2>&1; then echo "ok    two computers on the network"; else bad=1; echo "FAIL  two computers on the network"; grep -aE "^FAIL|FAILED|panicked" shots/two.log; fi; fi
if [ -z "$2" ]; then if timeout 150 python tests/update.py > shots/update.log 2>&1; then echo "ok    an update from end to end"; else bad=1; echo "FAIL  an update from end to end"; grep -aE "^FAIL|FAILED|panicked" shots/update.log; fi; fi
for f in tests/e2e/*"$2"*.txt; do
  n=$(basename "$f" .txt); H="$(pwd -W)/.preview-home/e2e"; rm -rf "$H" 2>/dev/null; mkdir -p "$H/tmp"
  if DISPATCH_NATIVE_HOME="$H" TEMP="$H/tmp" TMP="$H/tmp" timeout 150 python tools/drive.py "$f" > "shots/e2e-$n.log" 2>&1; then echo "ok    $n"; else bad=1; echo "FAIL  $n"; grep -E "FAIL|SHIFT|EXITED|panicked" "shots/e2e-$n.log" | head -5; fi
done
[ $bad = 0 ] && echo "All good" ; exit $bad
