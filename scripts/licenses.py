"""Prints the license texts of everything built into the program, for the archives people download."""

import json
import pathlib
import subprocess
import sys

names = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "COPYRIGHT")
built = {}
# The program, and the panel inside it.
for manifest in ("Cargo.toml", "panel/Cargo.toml"):
    command = ["cargo", "metadata", "--locked", "--format-version", "1", "--manifest-path", manifest]
    data = json.loads(subprocess.run(command, check=True, capture_output=True).stdout)
    packages = {package["id"]: package for package in data["packages"]}
    nodes = {node["id"]: node for node in data["resolve"]["nodes"]}
    seen, todo = set(), [data["resolve"]["root"]]
    while todo:
        known = todo.pop()
        if known not in seen:
            seen.add(known)
            package = packages[known]
            built[package["name"], package["version"]] = package
            # Only what is linked in: neither tests nor build scripts.
            todo += [dep["pkg"] for dep in nodes[known]["deps"] if any(kind["kind"] is None for kind in dep["dep_kinds"])]

sys.stdout.reconfigure(encoding="utf-8")
for _, package in sorted(built.items()):
    print(f"\n{'=' * 80}\n{package['name']} {package['version']} ({package['license']})\n{package['repository'] or ''}\n")
    folder = pathlib.Path(package["manifest_path"]).parent
    for file in sorted(folder.iterdir()):
        if file.is_file() and file.name.upper().startswith(names):
            print(file.read_text(encoding="utf-8", errors="replace"))
