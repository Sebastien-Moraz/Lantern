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
#
# The APK is signed with the release keystore (android/keystore.properties or the
# LANTERN_KEYSTORE_* variables, see android/app/build.gradle.kts). Without one, the debug
# key has to be asked for:
#   scripts/build-android.sh -PallowDebugSigning
# (the arguments are handed to Gradle)
set -euo pipefail

CMDLINE_TOOLS=16111833
CMDLINE_TOOLS_SHA256=0877a1d048fe4a24efe2eff536ca4223f7adeb58648bb81909d33c446918cfa8
root=$(cd "$(dirname "$0")/.." && pwd)
sdk="$root/target/android-sdk"
dist="$root/target/android-dist"
mkdir -p "$sdk" "$dist"

if [ ! -x "$sdk/cmdline-tools/latest/bin/sdkmanager" ]; then
    echo "Downloading the Android command-line tools…"
    curl --proto '=https' --tlsv1.2 -fL -o "$sdk/cmdline-tools.zip" \
        "https://dl.google.com/android/repository/commandlinetools-linux-${CMDLINE_TOOLS}_latest.zip"
    echo "$CMDLINE_TOOLS_SHA256  $sdk/cmdline-tools.zip" | sha256sum -c --quiet
    rm -rf "$sdk/cmdline-tools"
    mkdir -p "$sdk/cmdline-tools"
    unzip -q "$sdk/cmdline-tools.zip" -d "$sdk/cmdline-tools"
    mv "$sdk/cmdline-tools/cmdline-tools" "$sdk/cmdline-tools/latest"
fi
if [ ! -d "$sdk/platforms/android-37.2" ] || [ ! -d "$sdk/build-tools/36.0.0" ]; then
    yes | "$sdk/cmdline-tools/latest/bin/sdkmanager" --licenses >/dev/null 2>&1 || true
    "$sdk/cmdline-tools/latest/bin/sdkmanager" "platform-tools" "platforms;android-37.2" "build-tools;36.0.0" >/dev/null
fi

# Dolby / DTS passthrough and audio filters: optional, see scripts/build-android-ffmpeg.sh
# (the same test as in android/app/build.gradle.kts)
ffmpeg="$root/target/android-ffmpeg/jniLibs"
custom=yes
for abi in arm64-v8a armeabi-v7a; do
    for lib in libavformat.so libavfilter.so; do
        [ -f "$ffmpeg/$abi/$lib" ] || custom=no
    done
done
libmpv=$(sed -n 's/^val libmpvVersion = "\(.*\)"/\1/p' "$root/android/app/build.gradle.kts")
built_for=$(cat "$root/target/android-ffmpeg/libmpv-version" 2>/dev/null || true)
if [ "$custom" = yes ] && [ "$built_for" != "$libmpv" ]; then
    echo "Warning: the custom ffmpeg was not built for libmpv $libmpv, run scripts/build-android-ffmpeg.sh again" >&2
    custom=no
fi
if [ "$custom" = yes ]; then
    echo "Custom ffmpeg: bundled (Dolby / DTS passthrough, audio filters), from $ffmpeg"
    # ffmpeg converts between its filters with "aresample": without it none of them starts
    for abi in arm64-v8a armeabi-v7a; do
        grep -qa "Resample audio data" "$ffmpeg/$abi/libavfilter.so" ||
            echo "Warning: libavfilter.so ($abi) has no aresample filter, the audio filters will not work" >&2
    done
else
    echo "Custom ffmpeg: not bundled, no passthrough nor audio filters (optional: scripts/build-android-ffmpeg.sh)"
fi

cd "$root/android"
echo "sdk.dir=$sdk" > local.properties
./gradlew :app:assembleRelease "$@"
cp app/build/outputs/apk/release/app-release.apk "$dist/Lantern-tv.apk"
echo "Done: $dist/Lantern-tv.apk"
ls -la "$dist"
