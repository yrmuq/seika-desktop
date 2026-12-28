"""Collect upstream notices for dependencies distributed in the package."""

import json
import sys
from pathlib import Path

assets = Path(__file__).resolve().parents[1] / "assets"
for title, notice in [
    ("Manrope (OFL-1.1)", "fonts/OFL.txt"),
    ("Seika Emoji, derived from Noto Color Emoji (OFL-1.1)", "fonts/OFL-NotoColorEmoji.txt"),
    ("Inter (OFL-1.1)", "fonts/OFL-Inter.txt"),
    ("Lucide", "Lucide-LICENSE.txt"),
]:
    print(f"## {title}\n")
    print((assets / notice).read_text(encoding="utf-8"))

metadata = json.load(sys.stdin)
packages = {package["id"]: package for package in metadata["packages"]}
nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
app = next(package["id"] for package in packages.values() if package["name"] == "seika-gui")
queue = [app]
visited = set()

while queue:
    current = queue.pop()
    if current in visited:
        continue
    visited.add(current)
    queue.extend(
        dep["pkg"]
        for dep in nodes[current]["deps"]
        if any(kind["kind"] is None for kind in dep["dep_kinds"])
    )

for package in sorted((packages[id_] for id_ in visited), key=lambda p: (p["name"], p["version"])):
    root = Path(package["manifest_path"]).parent
    if package["source"] is None and not root.is_relative_to(Path(metadata["workspace_root"]) / "vendor"):
        continue
    paths = (
        path
        for path in root.iterdir()
        if path.is_file()
        and path.name.upper().startswith(
            ("LICENSE", "LICENCE", "COPYING", "NOTICE", "PATENTS", "OFL", "UFL")
        )
    )
    print(f"## {package['name']} {package['version']} ({package['license']})\n")
    for path in sorted(paths):
        print(f"### {path.relative_to(root)}\n\n{path.read_text(errors='replace')}\n")
