"""Use PengVIn's station example for a temporary mocked title, never for distribution."""

import re
from pathlib import Path

SOURCE = Path(__file__).resolve().parents[2] / "PengVIn/mods/spotify-radio/src"

SITES = (
    0x4B40, 0x4D9DAB0, 0x4F97130, 0x1984410, 0x242ECB0,
    0x4C08390, 0x5335960, 0x19843C9, 0x12AC20, 0x530D3F2,
    0x530D61D, 0x530D5E0, 0x4FFE10,
)


def parse(values):
    return bytes(int(v.strip(), 0) for v in values.split(",") if v.strip())


def section(filename, start, end):
    code = (SOURCE / filename).read_text()
    return code.split(start, 1)[1].split(end, 1)[0]


def signatures():
    entries = {}
    for code in [
        section("title.rs", "pub const SIGNATURES", "impl Title"),
        section("metadata.rs", "pub fn validate", "pub fn stage"),
    ]:
        for address, values in re.findall(r"\(\s*(0x[\da-f]+),\s*&\[([^\]]+)\]", code):
            entries.setdefault(int(address, 0), parse(values))
    entries[0x4FFE10] = parse(section("station_label.rs", "SIGNATURE: &[u8] = &[", "]"))
    for address in SITES:
        yield address, entries[address]


def checksum(data):
    value = 0xcbf29ce484222325
    for byte in data:
        value = ((value ^ byte) * 0x100000001b3) & 0xffffffffffffffff
    return value


if __name__ == "__main__":
    for address, data in signatures():
        print(f"    ({address:#x}, {len(data)}, {checksum(data):#018x}),")
