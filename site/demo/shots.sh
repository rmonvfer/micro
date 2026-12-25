#!/bin/sh
# Shoot every frame the landing page uses into site/assets/shots.
#   shots.sh [work-directory]
set -eu
here=$(cd "$(dirname "$0")" && pwd)
work=${1:-"${TMPDIR:-/tmp}/micro-shots"}
out="$here/../assets/shots"
mkdir -p "$work" "$out"

run() { # name mode family script
  printf '%s\n' "$4" > "$work/$1.cmd"
  "$here/shoot.sh" "$work/$1" "$2" "$3" "$work/$1.cmd" | grep -v '^ok' || true
}
keep() { cwebp -quiet -q 88 "$work/$1/$2.png" -o "$out/$3.webp"; }

open='wait 2200
resize 1440 900
draw
wait 500'

run main dark "T3 Code" "$open
key cmd-shift-d
wait 600
shot review
surface terminal
wait 800
type ./check.sh
key enter
wait 900
shot terminal
key cmd-shift-p
wait 400
type usage
wait 300
key enter
wait 900
shot usage"
keep main review review
keep main terminal terminal
keep main usage usage

run picker dark "T3 Code" "$open
key cmd-shift-m
wait 600
shot picker
key escape
key cmd-shift-p
wait 500
shot palette"
keep picker picker picker
keep picker palette palette

# A subshell keeps each variant's settings out of the runs that follow.
(
  export DEMO_TRANSCRIPT=verbose DEMO_SETTINGS='{"tool_call_visibility":"verbose","expand_tools":true}'
  run work dark "T3 Code" "$open
scroll 700 400 600
wait 500
shot work"
)
keep work work work

(
  export DEMO_SPLIT=1
  run split dark "T3 Code" "$open
shot split"
)
keep split split split

run light light "T3 Code" "$open
key cmd-shift-d
wait 600
shot light"
keep light light light

for theme in "Ocean:dark" "Ember:dark" "Iris:light" "Grove:light"; do
  family=${theme%%:*}; mode=${theme##*:}
  name=$(printf '%s' "$family" | tr 'A-Z' 'a-z')
  run "theme-$name" "$mode" "$family" "wait 2200
resize 1200 760
draw
wait 500
shot theme"
  keep "theme-$name" theme "theme-$name"
done
ls -la "$out"
