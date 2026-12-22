#!/bin/bash
# Builds target/Lens.app, signed with your Apple Development certificate. The keychain
# recognises the app by that signature, so a login survives rebuilds.
#
#     app/macos/bundle.sh            a release build
#     app/macos/bundle.sh dev        a debug build, which can use the fake Gmail
set -euo pipefail
cd "$(dirname "$0")/../.."

profile=${1:-release}
identity=${SIGN_IDENTITY:-Apple Development}
folder=$profile
[ "$profile" = dev ] && folder=debug

cargo build --package app --profile "$profile"

app=target/Lens.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp app/macos/Info.plist "$app/Contents/"
cp "target/$folder/app" "$app/Contents/MacOS/lens"

icons=$(mktemp -d)/icon.iconset
mkdir "$icons"
for size in 16 32 128 256 512; do
    sips -z $size $size app/macos/icon.png --out "$icons/icon_${size}x$size.png" >/dev/null
    sips -z $((size * 2)) $((size * 2)) app/macos/icon.png \
        --out "$icons/icon_${size}x$size@2x.png" >/dev/null
done
iconutil --convert icns --output "$app/Contents/Resources/icon.icns" "$icons"

codesign --force --options runtime --timestamp=none --sign "$identity" "$app"
codesign --verify --strict "$app"
echo "$PWD/$app"
