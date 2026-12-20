"""Load our release ELF in the SDK's mock host, using generated sine waves only."""

import os
import shutil
import subprocess
import tempfile
from pathlib import Path

from contracts import signatures

ROOT = Path(__file__).resolve().parents[1]
SDK = ROOT.parent / "PengVIn/crates/pengvin-mod"


def build_host(tmp):
    # Reuse the SDK's private mock table without modifying the checkout.
    src = tmp / "src"
    shutil.copytree(SDK / "src", src)
    lib = src / "lib.rs"
    anchor = "mod tests {"
    code = lib.read_text()
    if code.count(anchor) != 1:
        raise RuntimeError(f"Expected one test module in {lib}")
    lib.write_text(code.replace(anchor, anchor + '\n    include!("radio_smoke.rs");'))

    smoke = (ROOT / "tests/radio_smoke.rs.inc").read_text()
    wheel = (ROOT / "tests/wheel_mock.rs.inc").read_text()
    (src / "radio_smoke.rs").write_text(smoke.replace("// WHEEL_MOCK", wheel))
    checks = "".join(f"put(BASE+{addr}, &{list(data)});\n" for addr, data in signatures())
    (src / "checks.rs").write_text("{\n" + checks + "}")

    subprocess.run(
        ["rustc", "--edition=2024", "--test", lib, "-o", tmp / "host"],
        env=dict(os.environ, CARGO_MANIFEST_DIR=str(SDK)),
        check=True,
    )


def generate_tracks(tmp):
    ffmpeg = ["ffmpeg", "-v", "error", "-f", "lavfi", "-i"]
    cover = tmp / "cover.png"
    subprocess.run([*ffmpeg, "color=red:size=150x100", "-frames:v", "1", cover], check=True)

    for ext in ["wav", "flac", "mp3", "ogg", "m4a", "aac"]:
        # Check the WAV halfway through and keep the FLAC cover visible across
        # multiple draws. The mock drains audio faster than real time.
        duration = {"wav": 2, "flac": 1}.get(ext, 0.25)
        rate = 96000 if ext == "flac" else 44100
        tone = f"sine=frequency=440:sample_rate={rate}:duration={duration}"
        command = [*ffmpeg, tone]
        if ext == "flac":
            command.extend(["-i", cover, "-map", "0:a", "-map", "1:v"])
            command.extend(["-c:v", "copy", "-disposition:v", "attached_pic", "-ac", "1"])
        else:
            command.extend(["-ac", "2"])
        subprocess.run([*command, tmp / f"tone.{ext}"], check=True)


def main():
    subprocess.run(["cargo", "build", "--release", "--locked"], cwd=ROOT, check=True)
    with tempfile.TemporaryDirectory(prefix="radio-smoke-") as temp:
        tmp = Path(temp)
        generate_tracks(tmp)
        build_host(tmp)
        shutil.copy(ROOT / "target/release/libcustom_radio.so", tmp)
        for unlocked in (22, 23, 24):
            print(f"Testing {unlocked} unlocked stations", flush=True)
            env = dict(os.environ, RADIO_TEST_UNLOCKED=str(unlocked))
            subprocess.run(
                ["./host", "radio_smoke", "--nocapture"], cwd=tmp, env=env, check=True, timeout=20
            )


if __name__ == "__main__":
    main()
