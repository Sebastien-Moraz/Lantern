#!/bin/bash
# Builds Lantern for Android TV.
#
# Output: target/android-dist/Lantern-tv.apk, to install on the TV device:
#   adb connect <address of the device>   (developer mode and USB debugging enabled)
#   adb install -r target/android-dist/Lantern-tv.apk
#
# The Android SDK is downloaded once into target/android-sdk/ (nothing is installed
# system-wide). Running this script accepts the Android SDK licences.
# Requirements: a JDK (17 or later), curl, unzip.
set -euo pipefail

CMDLINE_TOOLS=16111833
root=$(cd "$(dirname "$0")/.." && pwd)
sdk="$root/target/android-sdk"
dist="$root/target/android-dist"
mkdir -p "$sdk" "$dist"

if [ ! -x "$sdk/cmdline-tools/latest/bin/sdkmanager" ]; then
    echo "Downloading the Android command-line tools…"
    curl -fL -o "$sdk/cmdline-tools.zip" \
        "https://dl.google.com/android/repository/commandlinetools-linux-${CMDLINE_TOOLS}_latest.zip"
    rm -rf "$sdk/cmdline-tools"
    mkdir -p "$sdk/cmdline-tools"
    unzip -q "$sdk/cmdline-tools.zip" -d "$sdk/cmdline-tools"
    mv "$sdk/cmdline-tools/cmdline-tools" "$sdk/cmdline-tools/latest"
fi
if [ ! -d "$sdk/platforms/android-37.2" ] || [ ! -d "$sdk/build-tools/36.0.0" ]; then
    yes | "$sdk/cmdline-tools/latest/bin/sdkmanager" --licenses >/dev/null 2>&1 || true
    "$sdk/cmdline-tools/latest/bin/sdkmanager" "platform-tools" "platforms;android-37.2" "build-tools;36.0.0" >/dev/null
fi

cd "$root/android"
echo "sdk.dir=$sdk" > local.properties
./gradlew :app:assembleRelease
cp app/build/outputs/apk/release/app-release.apk "$dist/Lantern-tv.apk"
echo "Done: $dist/Lantern-tv.apk"
ls -la "$dist"
