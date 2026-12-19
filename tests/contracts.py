"""Use PengVIn's station example for a temporary mocked title, never for distribution."""
from pathlib import Path
import re

source = Path(__file__).resolve().parents[2] / "PengVIn/mods/spotify-radio/src"
def parse(values):
    return bytes(int(v.strip(), 0) for v in values.split(",") if v.strip())

def signatures():
    entries = {}
    for filename in ["title.rs", "metadata.rs"]:
        code = (source / filename).read_text()
        code = code.split("pub const SIGNATURES")[1].split("impl Title")[0] if filename == "title.rs" else code.split("pub fn validate")[1].split("pub fn stage")[0]
        for address, values in re.findall(r"\(\s*(0x[\da-f]+),\s*&\[([^\]]+)\]", code):
            entries.setdefault(int(address, 0), parse(values))
    code = (source / "station_label.rs").read_text()
    entries[0x4ffe10] = parse(code.split("SIGNATURE: &[u8] = &[")[1].split("]")[0])
    for address in [0x4b40,0x4d9dab0,0x4f97130,0x1984410,0x242ecb0,0x4c08390,
                    0x5335960,0x19843c9,0x12ac20,0x530d3f2,0x530d61d,0x530d5e0,0x4ffe10]:
        yield address, entries[address]

def checksum(data):
    value = 0xcbf29ce484222325
    for byte in data:
        value = ((value ^ byte) * 0x100000001b3) & 0xffffffffffffffff
    return value

if __name__ == "__main__":
    for address, data in signatures():
        print(f"    ({address:#x}, {len(data)}, {checksum(data):#018x}),")
