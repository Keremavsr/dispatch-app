#!/bin/sh
# Plays a steps file with its own home and made-up conversation (shots/talk.jsonl is played when a message is sent).
cd "$(dirname "$0")/.." && H="$(pwd -W)/.preview-home/chat-home" && mkdir -p "$H/tmp" && DISPATCH_NATIVE_HOME="$H" TEMP="$H/tmp" TMP="$H/tmp" DISPATCH_NATIVE_REHEARSAL="$(pwd -W)/shots/talk.jsonl" python tools/drive.py "$@"
