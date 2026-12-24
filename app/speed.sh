#!/bin/sh
# Measures how fast Lens is with a made-up mailbox, 20,000 messages unless told otherwise:
#
#     app/speed.sh [MESSAGES]
#
# It stays in the background, and the mailbox is kept in target/speed for the next time.
set -eu
cd "$(dirname "$0")/.."
count=${1:-20000}
made=$PWD/target/speed/$count
if [ ! -f "$made/done" ]; then
    cargo run -q --release --locked -p mail-core --example search_speed "$count" "$made"
    touch "$made/done"
fi
cargo build -q --profile speed --locked -p app --features driver,gpui-kit/driver-in-release
run=$(mktemp -d /tmp/lens-speed-XXXXXX)
trap 'rm -r "$run"' EXIT
cp "$made"/mail.db* "$run/"
# Nobody answers there, so that nothing but the window is measured.
MAIL_SPEED=1 MAIL_LOG_OPENS=1 MAIL_APPEARANCE=light GPUI_KIT_DRIVER="socket:$run/window" \
    MAIL_FAKE_GMAIL=http://127.0.0.1:1 MAIL_FAKE_DATABASE="$run/mail.db" MAIL_FAKE_TOKEN=x \
    target/speed/app
