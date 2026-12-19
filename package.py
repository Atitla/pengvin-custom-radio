"""Build the local preview. Only named package files and dependency notices enter the ZIP."""
from pathlib import Path
import json
import subprocess
import zipfile

root = Path(__file__).resolve().parent
subprocess.run(["cargo", "build", "--release", "--locked"], cwd=root, check=True)
meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--locked", "--format-version", "1"], cwd=root))
target = Path(meta["target_directory"])
name = "custom-radio"
archive = root.parent / "custom-radio-linux-x86_64.zip"
staged = archive.with_suffix(".zip.tmp")
with zipfile.ZipFile(staged, "w", compression=zipfile.ZIP_DEFLATED, strict_timestamps=False) as z:
    z.mkdir("Custom Radio Music/")
    for path in [root / "mod.toml", root / "README.md", target / "release/libcustom_radio.so"]:
        z.write(path, f"{name}/{path.name}")
    notices = []
    seen = set()
    for package in meta["packages"]:
        dep = package["name"]
        if dep == name:
            continue
        notices.append(f"{dep} {package['version']}  {package['license']}")
        folder = Path(package["manifest_path"]).parent
        directory = dep if dep not in seen else f"{dep}-{package['version']}"
        seen.add(dep)
        for path in sorted(folder.iterdir()):
            if path.name.startswith(("LICENSE", "COPYRIGHT", "NOTICE")) and path.is_file():
                z.write(path, f"{name}/licenses/{directory}/{path.name}")
    z.write(root.parent / "PengVIn/LICENSE", f"{name}/licenses/pengvin-mod/GPL-3.0.txt")
    z.write(root / "licenses/MPL-2.0.txt", f"{name}/licenses/symphonia/MPL-2.0.txt")
    z.writestr(f"{name}/licenses/dependencies.txt", "\n".join(notices) + "\n")
staged.replace(archive)
print(archive)
