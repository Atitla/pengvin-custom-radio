"""Load our release ELF in the SDK's mock host, using generated sine waves only."""
from pathlib import Path
import os
from contracts import signatures
import shutil
import subprocess
import tempfile

root = Path(__file__).resolve().parents[1]
sdk = root.parent / "PengVIn/crates/pengvin-mod"
subprocess.run(["cargo", "build", "--release", "--locked"], cwd=root, check=True)
with tempfile.TemporaryDirectory(prefix="radio-smoke-") as temp:
    tmp = Path(temp)
    # Reuse the SDK's private mock table without modifying the checkout.
    src = tmp / "src"
    shutil.copytree(sdk / "src", src)
    lib = src / "lib.rs"
    anchor = "mod tests {"
    assert lib.read_text().count(anchor) == 1
    lib.write_text(lib.read_text().replace(anchor, anchor + '\n    include!("radio_smoke.rs");'))
    (src / "radio_smoke.rs").write_text((root / "tests/radio_smoke.rs.inc").read_text()
        .replace("// WHEEL_MOCK", (root / "tests/wheel_mock.rs.inc").read_text()))
    (src / "checks.rs").write_text("{\n" + "".join(
        f"put(BASE+{addr}, &{list(data)});\n" for addr, data in signatures()) + "}")
    subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i",
                    "color=red:size=150x100", "-frames:v", "1", str(tmp / "cover.png")], check=True)
    for ext in ["wav", "flac", "mp3", "ogg", "m4a", "aac"]:
        rate = 96000 if ext == "flac" else 44100
        duration = 2 if ext == "wav" else 0.25
        subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i",
                        f"sine=frequency=440:sample_rate={rate}:duration={duration}",
                        *(["-i", str(tmp / "cover.png"), "-map", "0:a", "-map", "1:v",
                           "-c:v", "copy", "-disposition:v", "attached_pic"] if ext == "flac" else []),
                        "-ac", "1" if ext == "flac" else "2", str(tmp / f"tone.{ext}")], check=True)
    env = dict(os.environ, CARGO_MANIFEST_DIR=str(sdk))
    subprocess.run(["rustc", "--edition=2024", "--test", str(lib), "-o", str(tmp / "host")],
                   env=env, check=True)
    shutil.copy(root / "target/release/libcustom_radio.so", tmp)
    subprocess.run(["./host", "radio_smoke", "--nocapture"], check=True, cwd=tmp, timeout=20)
