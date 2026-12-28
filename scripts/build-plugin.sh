#!/bin/bash
# Builds Lantern.Server, the Jellyfin plugin (quote search, SyncPlay reactions), and runs its tests.
#
# Output: target/plugin-dist/Lantern.Server-<version>.zip, to extract on the server into
#   <Jellyfin data folder>/plugins/Lantern_<version>/   then restart Jellyfin.
#
# The .NET SDK and the packages are downloaded once into target/ (nothing is installed
# system-wide).
# Requirements: curl, zip.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
dist="$root/target/plugin-dist"
source="$root/server-plugin"
export DOTNET_ROOT="$root/target/dotnet"
export DOTNET_CLI_HOME="$root/target/dotnet-home"
export NUGET_PACKAGES="$root/target/nuget"
export DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1
dotnet="$DOTNET_ROOT/dotnet"
mkdir -p "$dist" "$DOTNET_CLI_HOME"

if ! "$dotnet" --list-sdks 2>/dev/null | grep -q '^10\.0\.'; then
    echo "Downloading the .NET 10 SDK…"
    curl -fL -o "$root/target/dotnet-install.sh" https://dot.net/v1/dotnet-install.sh
    bash "$root/target/dotnet-install.sh" --channel 10.0 --install-dir "$DOTNET_ROOT"
fi

# Also builds the plugin, in the same configuration (`--foreground` avoids SIGTTOU in vstest)
"$dotnet" build "$source/Lantern.Server.Tests" -c Release --disable-build-servers
timeout --foreground -k 5 120 "$dotnet" test "$source/Lantern.Server.Tests" -c Release --no-build --disable-build-servers </dev/null

version=$(sed -n 's:.*<Version>\(.*\)</Version>.*:\1:p' "$source/Lantern.Server/Lantern.Server.csproj")
zip="$dist/Lantern.Server-$version.zip"
rm -f "$zip"
# A single DLL: SQLite and everything else are already part of the server
zip -jqX "$zip" "$root/target/plugin-build/bin/Lantern.Server/release/Lantern.Server.dll" "$source/meta.json"
echo "Done: $zip"
ls -la "$zip"
