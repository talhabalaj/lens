#!/bin/sh
# Walks paths of the model with the real code. Usage: replay.sh [assumption_late …]
# A test that passes means that the path happens there too.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
copy="$repo/mail-core/tests/replay_sending.rs"
[ ! -e "$copy" ] || { echo "$copy is there already: look at it and delete it"; exit 2; }
trap 'rm -f "$copy"' EXIT INT TERM
cp "$here/replay.rs" "$copy"
cd "$repo"
cargo test --locked -p mail-core --test replay_sending --no-run
# They take a few seconds. macOS has no `timeout`.
perl -e 'alarm 60; exec @ARGV' cargo test --locked -q -p mail-core --test replay_sending -- "$@"
