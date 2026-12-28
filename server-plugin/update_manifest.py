#!/usr/bin/env python3
"""Adds a release of Lantern.Server to the Jellyfin plugin repository manifest.

Everything about the plugin comes from meta.json (the one shipped in the zip); the entry of
a version already listed is replaced. A missing manifest is created.
"""
import argparse
import datetime
import hashlib
import json
import pathlib

PLUGIN_FIELDS = ("guid", "name", "overview", "description", "owner", "category")


def version_key(entry):
    return tuple(int(part) for part in entry["version"].split("."))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", type=pathlib.Path, required=True)
    parser.add_argument("--meta", type=pathlib.Path, required=True)
    parser.add_argument("--zip", type=pathlib.Path, required=True)
    parser.add_argument("--url", required=True, help="public download URL of the zip")
    args = parser.parse_args()

    meta = json.loads(args.meta.read_text(encoding="utf-8"))
    manifest = []
    if args.manifest.exists():
        manifest = json.loads(args.manifest.read_text(encoding="utf-8"))

    plugin = next((p for p in manifest if p["guid"] == meta["guid"]), None)
    if plugin is None:
        plugin = {"versions": []}
        manifest.append(plugin)
    versions = plugin.pop("versions")
    plugin.update({field: meta[field] for field in PLUGIN_FIELDS})

    if any(v["version"] == meta["version"] for v in versions):
        print(
            f"::warning::Plugin version {meta['version']} is already published: its entry is replaced, "
            "but installed servers only update when the version number goes up."
        )
    versions = [v for v in versions if v["version"] != meta["version"]]
    versions.append(
        {
            "version": meta["version"],
            "changelog": meta["changelog"],
            "targetAbi": meta["targetAbi"],
            "sourceUrl": args.url,
            # Jellyfin checks the download against an MD5
            "checksum": hashlib.md5(args.zip.read_bytes()).hexdigest(),
            "timestamp": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        }
    )
    plugin["versions"] = sorted(versions, key=version_key, reverse=True)

    args.manifest.write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
