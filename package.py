"""Build the installer with only the named package files and dependency notices."""

import json
import subprocess
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
NAME = "custom-radio"
ARCHIVE = ROOT.parent / "custom-radio-linux-x86_64.zip"


def add_notices(bundle, packages):
    licenses = f"{NAME}/licenses"
    notices = []
    seen = set()
    for package in packages:
        dep = package["name"]
        if dep == NAME:
            continue
        version = package["version"]
        notices.append(f"{dep} {version}  {package['license']}")
        folder = Path(package["manifest_path"]).parent
        directory = dep if dep not in seen else f"{dep}-{version}"
        seen.add(dep)
        for path in sorted(folder.iterdir()):
            if path.name.startswith(("LICENSE", "COPYRIGHT", "NOTICE")) and path.is_file():
                bundle.write(path, f"{licenses}/{directory}/{path.name}")

    bundle.write(ROOT.parent / "PengVIn/LICENSE", f"{licenses}/pengvin-mod/GPL-3.0.txt")
    bundle.write(ROOT / "licenses/MPL-2.0.txt", f"{licenses}/symphonia/MPL-2.0.txt")
    bundle.writestr(f"{licenses}/dependencies.txt", "\n".join(notices) + "\n")


def build(archive):
    subprocess.run(["cargo", "build", "--release", "--locked"], cwd=ROOT, check=True)
    metadata = subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1"], cwd=ROOT
    )
    meta = json.loads(metadata)
    library = Path(meta["target_directory"]) / "release/libcustom_radio.so"

    # Replace the previous installer only after the new ZIP closes successfully.
    staged = archive.with_suffix(".zip.tmp")
    with zipfile.ZipFile(
        staged, "w", compression=zipfile.ZIP_DEFLATED, strict_timestamps=False
    ) as bundle:
        bundle.mkdir("Custom Radio Music/")
        for path in [ROOT / "mod.toml", ROOT / "README.md", library]:
            bundle.write(path, f"{NAME}/{path.name}")
        add_notices(bundle, meta["packages"])
    staged.replace(archive)


if __name__ == "__main__":
    build(ARCHIVE)
    print(ARCHIVE)
