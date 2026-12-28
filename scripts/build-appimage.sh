#!/bin/bash
# Packages Lantern for Linux as an AppImage (x86_64).
#
# Output: target/appimage-dist/Lantern-<version>-x86_64.AppImage
#
# libmpv is NOT bundled: the PC running the AppImage needs it installed (`mpv-libs`
# on Fedora, `libmpv2` on Debian / Ubuntu), in the same major version as the one of the
# build. The AppImage also needs a glibc at least as recent as the build machine's.
#
# appimagetool is downloaded once into target/ (nothing is installed system-wide).
# Requirements: cargo, libmpv development files, curl.
set -euo pipefail

APPIMAGETOOL=1.9.1
APPIMAGETOOL_SHA256=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
APPIMAGETOOL_URL="https://github.com/AppImage/appimagetool/releases/download/$APPIMAGETOOL/appimagetool-x86_64.AppImage"

root=$(cd "$(dirname "$0")/.." && pwd)
work="$root/target/appimage"
appdir="$work/Lantern.AppDir"
dist="$root/target/appimage-dist"
tool="$root/target/appimagetool-$APPIMAGETOOL-x86_64.AppImage"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -n 1)
output="$dist/Lantern-$version-x86_64.AppImage"

cd "$root"
cargo build --release

if [ ! -x "$tool" ]; then
    echo "Downloading appimagetool $APPIMAGETOOL…"
    mkdir -p "$root/target"
    curl --proto '=https' --tlsv1.2 -fL -o "$tool.part" "$APPIMAGETOOL_URL"
    echo "$APPIMAGETOOL_SHA256  $tool.part" | sha256sum -c --quiet
    chmod +x "$tool.part"
    mv "$tool.part" "$tool"
fi

rm -rf "$appdir"
mkdir -p "$appdir/usr/bin" "$appdir/usr/share/applications" "$appdir/usr/share/icons/hicolor/scalable/apps" "$dist"
install -m755 target/release/lantern "$appdir/usr/bin/lantern"
# the launcher and the icon are expected both at the root and in usr/share
install -m644 packaging/linux/lantern.desktop "$appdir/lantern.desktop"
install -m644 packaging/linux/lantern.desktop "$appdir/usr/share/applications/lantern.desktop"
install -m644 assets/lantern.svg "$appdir/lantern.svg"
install -m644 assets/lantern.svg "$appdir/usr/share/icons/hicolor/scalable/apps/lantern.svg"

cat > "$appdir/AppRun" <<'APPRUN'
#!/bin/sh
here=$(dirname "$(readlink -f "$0")")
exec "$here/usr/bin/lantern" "$@"
APPRUN
chmod +x "$appdir/AppRun"

# (--appimage-extract-and-run: works without FUSE, in a container too)
ARCH=x86_64 "$tool" --appimage-extract-and-run "$appdir" "$output"
echo "Done: $output"
ls -la "$dist"
