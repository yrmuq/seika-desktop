"""Build with the Seika file-drop fix without modifying the Cargo registry or vendor tree."""

import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


HERE = Path(__file__).resolve().parent
PATCH = HERE / "gpui-0.3.0.patch"
DROP = HERE / "file_drop.rs"


def patched_backend():
    args = ["cargo", "metadata", "--format-version=1", "--locked", "--filter-platform=x86_64-unknown-linux-gnu"]
    if "--offline" in sys.argv or "--frozen" in sys.argv:
        args.append("--offline")
    metadata = json.loads(subprocess.check_output(args))
    package, = (p for p in metadata["packages"] if p["name"] == "gpui_platform_linux")
    if package["version"] != "0.3.0":
        sys.exit("Recheck the Wayland file-drop fix against the new GPUI version")

    # Cargo paths overrides require the exact same manifest and dependency graph.
    root = Path(package["manifest_path"]).parent
    digest = hashlib.sha256(PATCH.read_bytes() + DROP.read_bytes()).hexdigest()
    target = Path(metadata["target_directory"]) / "seika-wayland" / digest
    if not target.exists():
        target.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=target.parent) as tmp:
            work = Path(tmp)
            shutil.copyfile(root / "Cargo.toml", work / "Cargo.toml")
            for directory, dirs, files in os.walk(root / "src"):
                dirs[:] = [d for d in dirs if ".env" not in d.lower()]
                for name in files:
                    if ".env" in name.lower() or not name.endswith(".rs"):
                        continue
                    src = Path(directory) / name
                    if src.is_symlink() or src.stat().st_nlink != 1:
                        sys.exit("Unexpected link in GPUI sources")
                    dst = work / src.relative_to(root)
                    dst.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(src, dst)
            shutil.copyfile(DROP, work / "src/linux/wayland/file_drop.rs")
            subprocess.run(["patch", "--batch", "--fuzz=0", "-p1", "-i", PATCH], cwd=work, check=True)
            try:
                work.rename(target)
            except OSError:
                if not target.is_dir():
                    raise
    return target


if __name__ == "__main__":
    config = "paths = [" + json.dumps(str(patched_backend())) + "]"
    os.execvp("cargo", ["cargo", sys.argv[1], "--config", config, *sys.argv[2:]])
