#!/bin/sh
# Run the app hidden against a demo workspace and save the frames a script asks for.
#   shoot.sh <directory> <dark|light> <theme-family> <script-file>
# The directory is recreated. Frames land in it as <name>.png.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
dir=$1; mode=$2; family=$3; script=$4
app="$here/../../target/debug/micro-app"
rm -rf "$dir"; mkdir -p "$dir"
python3 "$here/make_demo.py" "$dir" "$mode" "$family"
dir=$(cd "$dir" && pwd -P)
cp "$script" "$dir/cmd"
cd "$dir"
env -i PATH="$PATH" HOME="$dir" SHELL="$dir/test-shell" ZDOTDIR="$dir" TERM=xterm-256color \
  XDG_CONFIG_HOME="$dir/config" XDG_DATA_HOME="$dir/data" MICRO_DIR="$dir/micro" \
  HARNESS_CONTROL_DIR="$dir" HARNESS_CONTROL_HIDDEN=1 RUST_BACKTRACE=1 \
  OPENAI_API_KEY=demo XAI_API_KEY=demo GEMINI_API_KEY=demo ANTHROPIC_API_KEY=demo \
  "$app" --session-dir "$dir/sessions" </dev/null >"$dir/app.log" 2>&1 &
pid=$!
waited=0
while [ ! -f "$dir/out" ] && [ "$waited" -lt 90 ]; do sleep 1; waited=$((waited + 1)); done
kill "$pid" 2>/dev/null || true
cat "$dir/out"
