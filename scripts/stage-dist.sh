#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -lt 1 ] || [ "$#" -gt 2 ]; then
    echo "usage: $0 <target> [expected-version]" >&2
    exit 1
fi

target="$1"
expected_version="${2:-}"
archive="micro-${target}.tar.gz"

rm -rf dist/micro
mkdir -p dist/micro/bin dist/micro/licenses
cp target/release/micro dist/micro/bin/micro
cp LICENSE dist/micro/LICENSE
cp crates/micro-sandbox/LICENSE dist/micro/licenses/micro-sandbox-LICENSE
cp crates/micro-sandbox/NOTICE dist/micro/licenses/micro-sandbox-NOTICE
tar -czf "$archive" -C dist micro

root="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/micro-dist.XXXXXXXX")"
trap 'rm -rf "$root"' EXIT

tar -xzf "$archive" -C "$root"
binary="$root/micro/bin/micro"
test -x "$binary"
test -f "$root/micro/LICENSE"
test -f "$root/micro/licenses/micro-sandbox-LICENSE"
test -f "$root/micro/licenses/micro-sandbox-NOTICE"
"$binary" --help >/dev/null
actual_version="$("$binary" --version)"
echo "$actual_version"
if [ -n "$expected_version" ]; then
    test "$actual_version" = "micro ${expected_version}"
fi
