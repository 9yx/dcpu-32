#!/usr/bin/env python3
"""Write the built-in C.UTF-8 tables from an unpacked Unicode 17.0.0 UCD."""

import argparse
from itertools import groupby
from pathlib import Path


VERSION = "17.0.0"
LIMIT = 0x110000


def properties(path, selected):
    for line in path.read_text(encoding="utf-8").splitlines():
        data = line.partition("#")[0].strip()
        if not data:
            continue
        span, name, *_ = (field.strip() for field in data.split(";"))
        if name in selected:
            first, _, last = span.partition("..")
            yield int(first, 16), int(last or first, 16), name


def codepoints(path):
    for line in path.read_text(encoding="utf-8").splitlines():
        fields = line.split(";")
        code = int(fields[0], 16)
        name = fields[1]
        if name.endswith(", First>"):
            first = code
        elif name.endswith(", Last>"):
            yield first, code, fields
        else:
            yield code, code, fields


def emit(name, value_type, values):
    print()
    print(f"pub(super) const {name}: &[(u32, u32, {value_type})] = &[")
    for value, span in groupby(range(128, LIMIT), values.__getitem__):
        first = last = next(span)
        for last in span:
            pass
        if value:
            print(f"    (0x{first:x}, 0x{last:x}, {value}),")
    print("];")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ucd", type=Path)
    ucd = parser.parse_args().ucd
    if f"Version {VERSION} of the Unicode Standard" not in (ucd / "ReadMe.txt").read_text(encoding="utf-8"):
        parser.error(f"expected Unicode {VERSION}")

    flags = bytearray(LIMIT)
    widths = bytearray(LIMIT)
    lower = [0] * LIMIT
    upper = [0] * LIMIT
    alpha, small, capital, blank, control, space, printable = (1 << bit for bit in range(7))

    for first, last, fields in codepoints(ucd / "UnicodeData.txt"):
        category = fields[2]
        if category == "Cs":
            continue
        # POSIX digit/xdigit use ASCII. Other decimal digits join alnum via alpha.
        classes = alpha if category == "Nd" else 0
        if category in ("Cc", "Zl", "Zp"):
            classes |= control
        else:
            classes |= printable
        if category in ("Zl", "Zp"):
            classes |= space
        elif category == "Zs" and not fields[5].startswith("<noBreak>"):
            classes |= space | blank
        flags[first:last + 1] = bytes([classes]) * (last - first + 1)
        if category in ("Mn", "Me"):
            widths[first:last + 1] = bytes([1]) * (last - first + 1)
        if fields[12]:
            upper[first] = int(fields[12], 16) - first
        if fields[13]:
            lower[first] = int(fields[13], 16) - first

    derived = {"Alphabetic": alpha, "Lowercase": small | alpha, "Uppercase": capital | alpha}
    for first, last, name in properties(ucd / "DerivedCoreProperties.txt", {*derived, "Default_Ignorable_Code_Point"}):
        for code in range(first, last + 1):
            if name in derived:
                flags[code] |= derived[name]
            else:
                widths[code] = 1
    for first, last, _ in properties(ucd / "HangulSyllableType.txt", {"V", "T"}):
        widths[first:last + 1] = bytes([1]) * (last - first + 1)
    widths[0xAD] = 0  # Soft hyphen has width one in the built-in locale.
    widths[0x115F] = 2  # Leading Hangul filler occupies the syllable's columns.
    for first, last, _ in properties(ucd / "EastAsianWidth.txt", {"W", "F"}):
        for code in range(first, last + 1):
            if not widths[code]:
                widths[code] = 2

    print(f"// Generated from Unicode {VERSION} by scripts/generate-unicode-ctype.py.")
    print("// Unicode data terms are in UNICODE-LICENSE.txt.")
    print("// Each entry contains an inclusive start, end, and value.")
    emit("PROPERTIES", "u16", [value | (widths[code] << 7) if value & printable else value for code, value in enumerate(flags)])
    emit("LOWER", "i32", lower)
    emit("UPPER", "i32", upper)


if __name__ == "__main__":
    main()
