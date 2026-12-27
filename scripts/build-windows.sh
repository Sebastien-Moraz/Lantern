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
#   - libmpv for Windows (development files and libmpv-2.dll).
# Requirements: rustup, curl, tar, 7z.
set -euo pipefail

LLVM_MINGW=20261104
LLVM_MINGW_URL="https://github.com/mstorsjo/llvm-mingw/releases/download/$LLVM_MINGW/llvm-mingw-$LLVM_MINGW-ucrt-ubuntu-22.04-x86_64.tar.xz"
MPV_DEV=mpv-dev-x86_64-20261111-git-bcde6b93cc
MPV_DEV_URL="https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/20261111/$MPV_DEV.7z"
TARGET=x86_64-pc-windows-gnullvm

root=$(cd "$(dirname "$0")/.." && pwd)
sdk="$root/target/windows-sdk"
dist="$root/target/windows-dist/Lantern"
mkdir -p "$sdk"

if [ ! -x "$sdk/llvm-mingw/bin/x86_64-w64-mingw32-clang" ]; then
    echo "Downloading llvm-mingw $LLVM_MINGW…"
    curl -fL -o "$sdk/llvm-mingw.tar.xz" "$LLVM_MINGW_URL"
    mkdir -p "$sdk/llvm-mingw"
    tar -xJf "$sdk/llvm-mingw.tar.xz" -C "$sdk/llvm-mingw" --strip-components=1
fi
if [ ! -f "$sdk/mpv/libmpv.dll.a" ]; then
    echo "Downloading libmpv for Windows…"
    curl -fL -o "$sdk/mpv-dev.7z" "$MPV_DEV_URL"
    7z x -y -o"$sdk/mpv" "$sdk/mpv-dev.7z" >/dev/null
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
