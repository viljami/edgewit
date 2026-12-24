"""Writes standard.bin, classic.bin and uax_url_email.bin from the source code of Lucene 10.6, whose scanners JFlex
generated:

    python3 extract.py <lucene-core sources> <lucene-analysis-common sources>

A file is compressed with zlib. Numbers are little-endian and take two bytes, a character four:
states, classes, ranges; for each range its first character and its class; for each state the action when a token may end
there, or 0; for each state the next one for each class, or 65535 for none.
"""

import re
import struct
import sys
import zlib
from pathlib import Path

ESCAPES = {"t": 9, "n": 10, "r": 13, "b": 8, "f": 12, '"': 34, "'": 39, "\\": 92}
PIECE = re.compile(r"\\u([0-9a-f]{4})|\\([0-3]?[0-7]{1,2})|\\(.)|(.)", re.S)


def packed(source, name):
    """The numbers in the Java strings `name`_PACKED_0, _1 and so on."""
    numbers = []
    for text in re.findall(r"String %s_PACKED_\d+ =(.*?);\n" % name, source, re.S):
        for literal in re.findall(r'"((?:[^"\\]|\\.)*)"', text):
            for wide, octal, escape, plain in PIECE.findall(literal):
                numbers.append(int(wide, 16) if wide else int(octal, 8) if octal else ESCAPES[escape] if escape else ord(plain))
    return numbers


def runs(source, name):
    """The same where each number follows the count of how often it comes."""
    numbers = packed(source, name)
    return [value for count, value in zip(numbers[::2], numbers[1::2]) for _ in range(count)]


def tables(source):
    top, blocks = runs(source, "ZZ_CMAP_TOP"), runs(source, "ZZ_CMAP_BLOCKS")
    actions, attributes = runs(source, "ZZ_ACTION"), runs(source, "ZZ_ATTRIBUTE")
    rows, next_states = packed(source, "ZZ_ROWMAP"), runs(source, "ZZ_TRANS")
    classes = max(blocks) + 1

    ranges, last = [], None
    for char in range(0x110000):
        kind = blocks[top[char >> 8] | (char & 255)]
        if kind != last:
            ranges.append((char, kind))
            last = kind

    out = struct.pack("<3H", len(actions), classes, len(ranges))
    out += b"".join(struct.pack("<IH", *one) for one in ranges)
    # Bit 0 of the attributes says that a token may end in the state.
    ends = [action if attribute & 1 else 0 for action, attribute in zip(actions, attributes)]
    out += struct.pack("<%dH" % len(ends), *ends)
    for high, low in zip(rows[::2], rows[1::2]):
        start = high << 16 | low
        out += struct.pack("<%dH" % classes, *((state - 1) & 0xFFFF for state in next_states[start : start + classes]))
    return out


core, common = (Path(root) / "org/apache/lucene/analysis" for root in sys.argv[1:])
for java, name in (
    (core / "standard/StandardTokenizerImpl.java", "standard"),
    (common / "classic/ClassicTokenizerImpl.java", "classic"),
    (common / "email/UAX29URLEmailTokenizerImpl.java", "uax_url_email"),
):
    data = tables(java.read_text())
    Path(__file__).with_name(f"{name}.bin").write_bytes(zlib.compress(data, 9))
