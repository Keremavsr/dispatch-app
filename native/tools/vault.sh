#!/bin/sh
# Plays a steps file with a made-up vault switched on.
cd "$(dirname "$0")/.." && H="$(pwd -W)/.preview-home/vault-home" && DISPATCH_NATIVE_HOME="$H" TEMP="$H/tmp" TMP="$H/tmp" python tools/drive.py "$@"
