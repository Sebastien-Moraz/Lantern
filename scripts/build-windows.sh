#!/bin/bash
# Cross-compiles Lantern for Windows (x86_64) from Linux.
#
# Output: target/windows-dist/Lantern/ (lantern.exe + the DLLs it needs): copy the
# whole folder to a Windows PC and run lantern.exe. When Inno Setup's compiler (iscc)
# is on the PATH, also builds the installer: target/windows-dist/Lantern-<version>-setup.exe.
#
# The toolchain is downloaded once into target/windows-sdk/ (nothing is installed
# system-wide):
#   - llvm-mingw: C compiler and linker for Windows targets;
#   - libmpv for Windows (development files and libmpv-2.dll);
#   - fxc.exe, Microsoft's HLSL compiler (from the Windows SDK NuGet package), run
#     with Wine: GPUI's release builds embed precompiled Direct3D shaders.
# Requirements: rustup, curl, tar, 7z, wine.
set -euo pipefail

LLVM_MINGW=20261104
LLVM_MINGW_SHA256=919380403de87dca3c581c2053230cd298af5e891286628ba0613b7fed370926
LLVM_MINGW_URL="https://github.com/mstorsjo/llvm-mingw/releases/download/$LLVM_MINGW/llvm-mingw-$LLVM_MINGW-ucrt-ubuntu-22.04-x86_64.tar.xz"
MPV_DEV=mpv-dev-x86_64-20261111-git-bcde6b93cc
MPV_DEV_SHA256=273c079b11ea5575822f972756f4c9a71149a5c10130353abeb8586738938452
MPV_DEV_URL="https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/20261111/$MPV_DEV.7z"
WIN_SDK=10.0.26100.9457
WIN_SDK_URL="https://api.nuget.org/v3-flatcontainer/microsoft.windows.sdk.cpp/$WIN_SDK/microsoft.windows.sdk.cpp.$WIN_SDK.nupkg"
WIN_SDK_SHA256=1c8b332abba402808880ddba4d70e663f834ded44cf4771a2c191e9485e7cdcd
TARGET=x86_64-pc-windows-gnullvm

root=$(cd "$(dirname "$0")/.." && pwd)
sdk="$root/target/windows-sdk"
dist="$root/target/windows-dist/Lantern"
mkdir -p "$sdk"

if [[ ! -x "$sdk/llvm-mingw/bin/x86_64-w64-mingw32-clang" ]]; then
    echo "Downloading llvm-mingw $LLVM_MINGW…"
    curl --proto '=https' --tlsv1.2 -fL -o "$sdk/llvm-mingw.tar.xz" "$LLVM_MINGW_URL"
    echo "$LLVM_MINGW_SHA256  $sdk/llvm-mingw.tar.xz" | sha256sum -c --quiet
    mkdir -p "$sdk/llvm-mingw"
    tar -xJf "$sdk/llvm-mingw.tar.xz" -C "$sdk/llvm-mingw" --strip-components=1
fi
if [[ ! -f "$sdk/mpv/libmpv.dll.a" ]]; then
    echo "Downloading libmpv for Windows…"
    curl --proto '=https' --tlsv1.2 -fL -o "$sdk/mpv-dev.7z" "$MPV_DEV_URL"
    echo "$MPV_DEV_SHA256  $sdk/mpv-dev.7z" | sha256sum -c --quiet
    7z x -y -o"$sdk/mpv" "$sdk/mpv-dev.7z" >/dev/null
fi
if [[ ! -f "$sdk/fxc/fxc.exe" ]]; then
    echo "Downloading the HLSL compiler (Windows SDK $WIN_SDK)…"
    curl --proto '=https' --tlsv1.2 -fL -o "$sdk/winsdk.nupkg" "$WIN_SDK_URL"
    echo "$WIN_SDK_SHA256  $sdk/winsdk.nupkg" | sha256sum -c --quiet
    rm -rf "$sdk/fxc.tmp"
    7z e -y -o"$sdk/fxc.tmp" "$sdk/winsdk.nupkg" \
        'c/bin/*/x64/fxc.exe' 'c/bin/*/x64/d3dcompiler_47.dll' >/dev/null
    mv -T "$sdk/fxc.tmp" "$sdk/fxc"
    rm "$sdk/winsdk.nupkg"
fi
rustup target add "$TARGET" >/dev/null

export PATH="$sdk/llvm-mingw/bin:$PATH"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER=x86_64-w64-mingw32-clang
export CC_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-clang
export CXX_x86_64_pc_windows_gnullvm=x86_64-w64-mingw32-clang++
export AR_x86_64_pc_windows_gnullvm=llvm-ar
# build.rs: where to find libmpv.dll.a
export MPV_LIB_DIR="$sdk/mpv"

cd "$root"

# GPUI's build.rs only runs fxc.exe on a Windows host: compile the shaders here, with
# the same modules, entry points, profiles and flags, and hand it the .cso files.
manifest=$(cargo metadata --format-version 1 --locked --filter-platform "$TARGET" |
    grep -o '"manifest_path":"[^"]*/gpui_renderer_d3d11[^"/]*/Cargo.toml"' | cut -d'"' -f4)
hlsl="$(dirname "$manifest")/src/shaders.hlsl"
# A new GPUI version or compiler gets its own cache directory.
key=$( (echo "$WIN_SDK"; cat "$hlsl" "$(dirname "$manifest")/build.rs") | sha256sum | cut -c1-16)
shaders="$sdk/shaders/$key"
if [[ ! -d "$shaders" ]]; then
    command -v wine >/dev/null || { echo "wine is required to compile the shaders" >&2; exit 1; }
    echo "Compiling Direct3D shaders…"
    work=$(mktemp -d "$sdk/shaders.XXXXXX")
    # A throwaway Wine prefix: the user's own one is left alone.
    export WINEPREFIX="$work/prefix" WINEDEBUG=-all
    export WINEDLLOVERRIDES='d3dcompiler_47=n;winemenubuilder.exe,mscoree,mshtml=d'
    trap 'wineserver -k >/dev/null 2>&1 || true; rm -rf "$work"' EXIT
    mkdir "$work/cso"
    cp "$hlsl" "$work/cso/shaders.hlsl"
    for module in quad opaque_quad shadow path_tile underline \
        monochrome_sprite subpixel_sprite polychrome_sprite; do
        for stage in vertex:vs fragment:ps; do
            entry="${module}_${stage%:*}"
            # Relative file names: fxc takes a leading "/" for an option.
            (cd "$work/cso" && env -u DISPLAY -u WAYLAND_DISPLAY wine "$sdk/fxc/fxc.exe" \
                /nologo /T "${stage#*:}_4_1" /E "$entry" /Fo "${module}_${stage#*:}.cso" \
                /O3 shaders.hlsl) >"$work/fxc.log" 2>&1 ||
                { echo "Shader compilation failed for $entry:" >&2; cat "$work/fxc.log" >&2; exit 1; }
        done
    done
    rm "$work/cso/shaders.hlsl"
    mkdir -p "$sdk/shaders"
    mv -T "$work/cso" "$shaders"
fi
export GPUI_SHADERS_DIR="$shaders"

cargo build --release --target "$TARGET"

mkdir -p "$dist"
cp "target/$TARGET/release/lantern.exe" "$sdk/mpv/libmpv-2.dll" "$dist/"
# C++/Rust unwinding runtime of llvm-mingw, needed next to the executable
cp "$sdk/llvm-mingw/x86_64-w64-mingw32/bin/libunwind.dll" "$dist/"
echo "Done: $dist"
ls -la "$dist"

if command -v iscc >/dev/null; then
    version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
    iscc "/DAppVersion=$version" packaging/windows/lantern.iss
    echo "Done: target/windows-dist/Lantern-$version-setup.exe"
else
    echo "Installer: not built, iscc (Inno Setup 6) not found (see packaging/windows/lantern.iss)"
fi
