#!/bin/sh
set -eu

sdk=${ANDROID_SDK_ROOT:-${ANDROID_HOME:-}}
if [ -z "$sdk" ]; then
  echo "Set ANDROID_SDK_ROOT or ANDROID_HOME to an Android SDK." >&2
  exit 1
fi
directory=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/micro-android-pointer.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/classes" "$work/dex"
javac --release 8 -classpath "$sdk/platforms/android-34/android.jar" \
  -d "$work/classes" "$directory/MicroPointer.java"
"$sdk/build-tools/34.0.0/d8" --min-api 26 --output "$work/dex" \
  "$work/classes/MicroPointer.class"
cp "$work/dex/classes.dex" "$directory/micro-pointer.dex"
