#!/bin/bash
# Rebuilds two libraries of the Android libmpv (dev.jdtech.mpv:libmpv) with what its
# published build leaves out:
#   - libavformat: the "spdif" muxer, which wraps a Dolby / DTS track for the HDMI
#     output (passthrough to an amplifier or a sound bar);
#   - libavfilter: the audio filters of the "Son" setting (dialogue boost, night mode).
#
# Same ffmpeg version and same options as the published build, so that the two
# libraries take the place of the published ones next to the rest of libmpv, which is
# left untouched. Output: target/android-ffmpeg/jniLibs/<abi>/, picked up by the Gradle
# build of the app.
#
# The Android NDK and the sources (ffmpeg, Mbed TLS) are downloaded once into target/.
# Requirements: make, nasm, pkg-config, curl, tar, unzip, python3, and scripts/build-android.sh run
# once (Android SDK).
set -euo pipefail

# (versions of dev.jdtech.mpv:libmpv 1.1.0, see its buildscripts/include/depinfo.sh)
NDK=30.0.16248370
FFMPEG=9.0.2
FFMPEG_SHA256=8c3850283eb25fa026482078a04051e0be17347b09ef81a0849bec15a96e002e
MBEDTLS=3.6.7
MBEDTLS_SHA256=a7e8bcbec0e6f761b4af24f25677626b35f762f68eef79c08677a363212d11f6
API=26
LIBMPV=1.1.0
LIBMPV_SHA256=20fd972e70d8e73bf8900d911f3ae0eeae354606baeb0fe58caa1a6380e196aa

root=$(cd "$(dirname "$0")/.." && pwd)
sdk="$root/target/android-sdk"
work="$root/target/android-ffmpeg"
out="$work/jniLibs"
# which libmpv the libraries in $out were built for (also read by android/app/build.gradle.kts
# and scripts/build-android.sh): next to another version they would crash the app
stamp="$work/libmpv-version"
mkdir -p "$work/src"
if [ "$(cat "$stamp" 2>/dev/null)" != "$LIBMPV" ]; then
    rm -rf "$out" "$stamp"
fi

# fetch <url> <sha256> <file>: downloads the file unless it is there, and checks it either way
fetch() {
    if [ ! -f "$3" ]; then
        curl --proto '=https' --tlsv1.2 -fL -o "$3.part" "$1"
        mv "$3.part" "$3"
    fi
    if ! echo "$2  $3" | sha256sum -c --quiet; then
        rm -f "$3"
        echo "Wrong SHA-256, file deleted: $1" >&2
        exit 1
    fi
}

if [ ! -d "$sdk/ndk/$NDK" ]; then
    echo "Downloading the Android NDK…"
    yes | "$sdk/cmdline-tools/latest/bin/sdkmanager" --licenses >/dev/null 2>&1 || true
    "$sdk/cmdline-tools/latest/bin/sdkmanager" "ndk;$NDK" >/dev/null
fi
toolchain=$(echo "$sdk/ndk/$NDK/toolchains/llvm/prebuilt/"*)
export PATH="$toolchain/bin:$PATH"

cd "$work/src"
if [ ! -d "ffmpeg-$FFMPEG" ]; then
    echo "Downloading ffmpeg $FFMPEG…"
    fetch "https://ffmpeg.org/releases/ffmpeg-$FFMPEG.tar.xz" "$FFMPEG_SHA256" "ffmpeg-$FFMPEG.tar.xz"
    tar xf "ffmpeg-$FFMPEG.tar.xz"
fi
if [ ! -d "mbedtls-$MBEDTLS" ]; then
    echo "Downloading Mbed TLS $MBEDTLS…"
    fetch "https://github.com/Mbed-TLS/mbedtls/releases/download/mbedtls-$MBEDTLS/mbedtls-$MBEDTLS.tar.bz2" \
        "$MBEDTLS_SHA256" "mbedtls-$MBEDTLS.tar.bz2"
    tar xf "mbedtls-$MBEDTLS.tar.bz2"
fi
# the published libraries: the rebuilt ones are checked against them
aar="$work/src/libmpv-$LIBMPV.aar"
fetch "https://repo1.maven.org/maven2/dev/jdtech/mpv/libmpv/$LIBMPV/libmpv-$LIBMPV.aar" "$LIBMPV_SHA256" "$aar"
rm -rf "$work/published" && mkdir -p "$work/published" && unzip -q "$aar" 'jni/*' -d "$work/published"

build() {
    local abi=$1 arch=$2 cpu=$3 cc=$4 cflags=$5
    if [ -f "$out/$abi/libavformat.so" ] && [ -f "$out/$abi/libavfilter.so" ]; then
        return
    fi
    echo "== $abi"
    local prefix="$work/prefix/$abi" build="$work/build/$abi"
    rm -rf "$prefix" "$build"
    mkdir -p "$prefix" "$build"
    # (flat prefix: /usr/local -> /)
    ln -s . "$prefix/usr"
    ln -s . "$prefix/local"

    # Mbed TLS (HTTPS), as a static library linked into libavformat
    cp -r "$work/src/mbedtls-$MBEDTLS" "$build/mbedtls"
    # as in the published build: /dev/random, read since 3.6.6, blocks on the old kernels
    # of some TV boxes (the TLS handshake could then take minutes)
    (cd "$build/mbedtls" && ./scripts/config.py set MBEDTLS_PLATFORM_DEV_RANDOM '"/dev/urandom"')
    make -C "$build/mbedtls" -j"$(nproc)" CC="$cc" AR=llvm-ar no_test >"$build/mbedtls.log" 2>&1
    make -C "$build/mbedtls" DESTDIR="$prefix" install >>"$build/mbedtls.log" 2>&1

    mkdir -p "$build/ffmpeg"
    cd "$build/ffmpeg"
    PKG_CONFIG_SYSROOT_DIR="$prefix" PKG_CONFIG_LIBDIR="$prefix/lib/pkgconfig" \
        "$work/src/ffmpeg-$FFMPEG/configure" \
        --target-os=android --enable-cross-compile --cc="$cc" \
        --ar=llvm-ar --ranlib=llvm-ranlib --nm=llvm-nm --strip=llvm-strip \
        --arch="$arch" --cpu="$cpu" --pkg-config=pkg-config \
        --extra-cflags="-I$prefix/include $cflags" \
        --extra-ldflags="-L$prefix/lib -Wl,-O1,--icf=safe -Wl,-z,max-page-size=16384" \
        --enable-jni --enable-mediacodec --enable-mbedtls --disable-vulkan \
        --disable-static --enable-shared --enable-gpl --enable-version3 \
        --disable-stripping --disable-doc --disable-programs \
        --disable-muxers --disable-encoders --disable-devices --disable-filters \
        --disable-v4l2-m2m \
        --enable-muxer=spdif \
        --enable-filter=abuffer,abuffersink,aresample,acompressor,alimiter,pan,loudnorm,aformat,volume \
        >"$build/configure.log" 2>&1
    make -j"$(nproc)" >"$build/make.log" 2>&1

    mkdir -p "$out/$abi"
    llvm-strip --strip-unneeded -o "$out/$abi/libavformat.so" libavformat/libavformat.so
    llvm-strip --strip-unneeded -o "$out/$abi/libavfilter.so" libavfilter/libavfilter.so

    # every ffmpeg symbol the two libraries need must exist in the published ones
    # they will be loaded with (same version, but not the same list of components)
    local published="$work/published/jni/$abi" missing
    missing=$(
        comm -23 \
            <(llvm-nm -D --undefined-only "$out/$abi/libavformat.so" "$out/$abi/libavfilter.so" |
                awk '$1 == "U" {print $2}' | grep -E '^(av|ff_|sws|swr)' | sort -u) \
            <(llvm-nm -D --defined-only "$published"/libav*.so "$published"/libsw*.so \
                "$out/$abi/libavformat.so" "$out/$abi/libavfilter.so" | awk 'NF == 3 {print $3}' | sed 's/@@/@/' | sort -u)
    )
    if [ -n "$missing" ]; then
        echo "Symbols missing from the published libraries ($abi):" $missing
        rm -rf "${out:?}/$abi"
        exit 1
    fi
}

build arm64-v8a aarch64 armv8-a "aarch64-linux-android$API-clang" ""
build armeabi-v7a arm armv7-a "armv7a-linux-androideabi$API-clang" "-mfpu=neon -mcpu=cortex-a8"
build x86_64 x86_64 generic "x86_64-linux-android$API-clang" ""

echo "$LIBMPV" > "$stamp"
echo "Done: $out"
ls -la "$out"/*
