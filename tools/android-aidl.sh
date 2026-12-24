#!/usr/bin/env bash
set -euo pipefail
tools=$(find "$ANDROID_HOME/build-tools" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -1)
src=hosts/android/service
mkdir -p "$1"
for f in "$src"/cloud/gitwide/ampverse/addon/*.aidl; do
  "$tools/aidl" -p"$(find "$ANDROID_HOME/platforms" -name framework.aidl | sort -V | tail -1)" -I"$src" -o"$1" "$f"
done
