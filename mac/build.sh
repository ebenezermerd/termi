#!/bin/sh
# Builds "termi settings.app" in mac/build. Needs Rust and Apple's command line tools, not Xcode.
set -eu
cd "$(dirname "$0")/.."
cargo build --release --locked
app="mac/build/termi settings.app/Contents"
mkdir -p "$app/MacOS" "$app/Resources"
swiftc -O -parse-as-library -target "$(uname -m)-apple-macosx14.0" \
    mac/Sources/*.swift -o "$app/MacOS/TermiSettings"
# A new file, because the system stops a running program that was written over.
rm -f "$app/MacOS/termi"
cp target/release/termi "$app/MacOS/termi"
cp mac/Info.plist "$app/Info.plist"
cp mac/icon.icns mac/termi.command "$app/Resources/"
codesign --force --sign - "$app/MacOS/termi"
codesign --force --sign - "mac/build/termi settings.app"
echo "Built mac/build/termi settings.app"
