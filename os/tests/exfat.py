#!/usr/bin/env python3
"""Boot the shell with an independently formatted exFAT root."""
import argparse
import os
import select
import signal
from pathlib import Path
from struct import pack_into, unpack_from
from subprocess import PIPE, Popen, run
from tempfile import TemporaryDirectory
from time import monotonic, sleep
from zlib import crc32


GUEST_RAM_MIB = "32"


def fixture(path, programs, text, proc_collision=False):
    with path.open("wb") as disk:
        disk.truncate(16 << 20)
    run(["mkfs.exfat", "-L", "DCPU", str(path)], capture_output=True, check=True)
    data = bytearray(path.read_bytes())

    def integer(offset):
        return unpack_from("<I", data, offset)[0]

    sector = 1 << data[108]
    size = sector << data[109]
    heap = integer(88) * sector

    def offset(cluster):
        return heap + (cluster - 2) * size

    root = offset(integer(96))
    bitmap_entry = next(i for i in range(root, root + size, 32) if data[i] == 0x81)
    bitmap = offset(integer(bitmap_entry + 20))

    def reserve(payload):
        count = (len(payload) + size - 1) // size
        limit = integer(92) + 2

        def free(cluster):
            bit = cluster - 2
            return not data[bitmap + bit // 8] & (1 << (bit % 8))

        start = next(
            c for c in range(2, limit - count + 1)
            if all(free(i) for i in range(c, c + count))
        )
        for i in range(start - 2, start - 2 + count):
            data[bitmap + i // 8] |= 1 << (i % 8)
        begin = offset(start)
        data[begin:begin + len(payload)] = payload
        return start

    files = b"".join(entry(name, reserve(binary), len(binary)) for name, binary in programs)
    text_start = reserve(text)
    bin_start = reserve(files + bytes(size - len(files)))
    end = next(i for i in range(root, root + size, 32) if data[i] == 0)
    data[end:end + 192] = entry("bin", bin_start, size, True) + entry("hello", text_start, len(text))
    if proc_collision:
        shadow = b"disk entry shadowed by /proc\n"
        data[end + 192:end + 288] = entry("PrOc", reserve(shadow), len(shadow))
    data[112] = 255
    path.write_bytes(data)
    run(["fsck.exfat", "-n", str(path)], capture_output=True, check=True)


def check_touch_range(directory, emulator, image, touch_binary):
    disk = directory / "touch-range.img"
    events = directory / "touch-range.events"
    fixture(disk, [("touch", touch_binary.read_bytes())], b"timestamps\n")

    def hello_entry():
        volume = disk.read_bytes()
        sector = 1 << volume[108]
        cluster_size = sector << volume[109]
        heap, _, root = unpack_from("<III", volume, 88)
        offset = heap * sector + (root - 2) * cluster_size
        name = "hello".encode("utf-16le")
        for at in range(offset, offset + cluster_size, 32):
            if volume[at] == 0x85 and volume[at + 66:at + 66 + len(name)] == name:
                return volume[at:at + 32 * (1 + volume[at + 1])]
        raise AssertionError("missing exFAT fixture entry")

    def check(commands, expected):
        events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
        result = run([emulator, "run", image, "85000000", "--ram-mib", GUEST_RAM_MIB,
                      "--rtc-us", "1700000000000000", "--disk", str(disk),
                      "--events", str(events)], capture_output=True)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected + b"$ exit $?\nconsole: stopped\n", result

    original = hello_entry()
    for option in (b"-d 2200-01-01T00:00:00Z", b"-t 220001010000"):
        command = b"/bin/touch " + option + b" /hello /tmp/too-late"
        verify = b'test "$?" -eq 1 && test ! -e /tmp/too-late && pwd'
        check(command + b"\n" + verify + b"\nexit $?\n",
              b"$ " + command + b"\ntouch: /hello: cannot set times\n$ " + verify + b"\n/\n")
        assert hello_entry() == original, "out-of-range timestamp rewrote the exFAT entry"

    command = b"/bin/touch -t 220001010000 /created /tmp/too-late"
    verify = b'test "$?" -eq 1 && test -f /created && test ! -e /tmp/too-late && pwd'
    check(command + b"\n" + verify + b"\nexit $?\n",
          b"$ " + command + b"\ntouch: /created: cannot set times\n$ " + verify + b"\n/\n")

    # A range error when copying from a reference and an ordinary path error
    # still leave the remaining operands eligible for processing.
    command = b"/bin/touch -d 2200-01-01T00:00:00Z /tmp/reference"
    copy = b"/bin/touch -r /tmp/reference /hello /tmp/copied"
    verify = b'test "$?" -eq 1 && test -f /tmp/copied && pwd'
    check(command + b"\n" + copy + b"\n" + verify + b"\nexit $?\n",
          b"$ " + command + b"\n$ " + copy + b"\ntouch: /hello: cannot set times\n$ " + verify + b"\n/\n")
    assert hello_entry() == original, "out-of-range reference timestamp rewrote the exFAT entry"
    command = b"/bin/touch -t 202401010000 /missing/child /tmp/after-error"
    verify = b'test "$?" -eq 1 && test -f /tmp/after-error && pwd'
    check(command + b"\n" + verify + b"\nexit $?\n",
          b"$ " + command + b"\ntouch: /missing/child: cannot set times\n$ " + verify + b"\n/\n")
    command = b"/bin/touch -t 210712312359.58 /hello"
    verify = b'test "$?" -eq 0 && pwd'
    check(command + b"\n" + verify + b"\nexit $?\n",
          b"$ " + command + b"\n$ " + verify + b"\n/\n")
    assert hello_entry() != original, "valid timestamp did not update the exFAT entry"


def check_copy_times(directory, emulator, image, cat_binary, copy_binary, touch_binary):
    disk = directory / "copy-times.img"
    events = directory / "copy-times.events"
    payload = b"cross-mount copy\n"
    script = b"""
/bin/touch -t 202401020304.06 /hello &&
    /bin/cp -p /hello /tmp/from-exfat &&
    /bin/cp -p /tmp/from-exfat /from-tmp &&
    /bin/cat /from-tmp || exit 1
/bin/touch -t 220001010000 /tmp/from-exfat || exit 1
/bin/cp -p /tmp/from-exfat /range-copy 2>/tmp/copy-errors
test "$?" -eq 1 && /bin/cat /tmp/copy-errors /range-copy || exit 1
"""
    fixture(disk, [
        ("cat", Path(cat_binary).read_bytes()),
        ("cp", Path(copy_binary).read_bytes()),
        ("touch", touch_binary.read_bytes()),
        ("copy-times", script),
    ], payload)
    commands = b". /bin/copy-times\nexit $?\n"
    events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
    result = run([emulator, "run", image, "85000000", "--ram-mib", GUEST_RAM_MIB,
                  "--rtc-us", "1700000000000000", "--disk", str(disk),
                  "--events", str(events)], capture_output=True, check=True)
    assert b"Halted " in result.stderr, result
    assert result.stdout == (b"$ . /bin/copy-times\n" + payload
                             + b"cp: /tmp/from-exfat: cannot copy file or preserve its metadata\n"
                             + payload + b"$ exit $?\nconsole: stopped\n"), result
    run(["fsck.exfat", "-n", str(disk)], capture_output=True, check=True)


def checksum(payload):
    total = 0
    for byte in payload:
        total = ((total >> 1) + (total & 1) * 32768 + byte) & 65535
    return total


def entry(name, first, length, directory=False):
    records = bytearray(96)
    records[:2] = b"\x85\x02"
    pack_into("<H", records, 4, 0x10 if directory else 0x20)
    for offset in (8, 12, 16):
        pack_into("<I", records, offset, 0x00210000)
    records[32:34] = b"\xc0\x03"
    records[35] = len(name)
    pack_into("<H", records, 36, checksum(name.upper().encode("utf-16le")))
    pack_into("<Q", records, 40, length)
    pack_into("<IQ", records, 52, first, length)
    records[64] = 0xc1
    encoded = name.encode("utf-16le")
    records[66:66 + len(encoded)] = encoded
    pack_into("<H", records, 2, checksum(records[:2] + records[4:]))
    return records


def nested_texfat_growth_fixture(path, formatter):
    run([formatter, "new-texfat", str(path), "16", "--cluster-size", "512"], check=True)
    data = bytearray(path.read_bytes())
    fat, fat_size, heap, _, root = unpack_from("<5I", data, 80)

    def offset(cluster):
        return (heap + cluster - 2) * 512

    root_tail = unpack_from("<I", data, fat * 512 + 4 * root)[0]
    first = root_tail + 1
    for pair in range(2):
        bitmap = unpack_from("<I", data, offset(root) + 32 * pair + 20)[0]
        for cluster, next_cluster in [(first, first + 1), (first + 1, 0xffffffff)]:
            bit = cluster - 2
            data[offset(bitmap) + bit // 8] |= 1 << (bit % 8)
            pack_into("<I", data, (fat + pair * fat_size) * 512 + 4 * cluster, next_cluster)

    parent = entry("legacy", first, 1024, directory=True)
    parent[33] = 1
    pack_into("<H", parent, 2, checksum(parent[:2] + parent[4:]))
    end = offset(root) + 96
    data[end:end + len(parent) + 32] = parent + bytes(32)
    data[offset(first):offset(first) + 448:32] = bytes([1]) * 14
    old = entry("old", 0, 0)
    old[33] = 1
    pack_into("<H", old, 2, checksum(old[:2] + old[4:]))
    data[offset(first) + 352:offset(first) + 448] = old
    data[112] = 255
    path.write_bytes(data)
    return offset(first) + 352, old


def texfat_metadata_fixture(volume):
    fat, length, heap, clusters, root = unpack_from("<5I", volume, 80)
    assert volume[108] == 9
    size = 512 << volume[109]
    data = bytearray(volume[:heap * 512] + bytes(length * 512) + volume[heap * 512:])
    heap += length
    pack_into("<Q", data, 72, len(data) // 512)
    pack_into("<I", data, 88, heap)
    data[110] = 2

    def offset(cluster):
        return heap * 512 + (cluster - 2) * size

    root_offset = offset(root)
    root_entries = range(root_offset, root_offset + size, 32)
    bitmap_record = next(i for i in root_entries if data[i] == 0x81)
    first_file = next(i for i in root_entries if data[i] == 0x85)
    bitmap_cluster, bitmap_length = unpack_from("<IQ", data, bitmap_record + 20)
    assert bitmap_length <= size
    bitmap = offset(bitmap_cluster)
    free = (c for c in range(2, clusters + 2)
            if not data[bitmap + (c - 2) // 8] & (1 << ((c - 2) % 8)))
    alternate, directory, stable_data, victim_data, replaced_data, legacy_dir, nested_data = (
        next(free) for _ in range(7)
    )
    for cluster in (alternate, directory, stable_data, victim_data, replaced_data, legacy_dir, nested_data):
        data[bitmap + (cluster - 2) // 8] |= 1 << ((cluster - 2) % 8)
    pack_into("<I", data, fat * 512 + root * 4, directory)
    pack_into("<I", data, fat * 512 + directory * 4, 0xffffffff)

    files = data[first_file:first_file + 192]
    old_dir = entry("legacy-dir", legacy_dir, size, True)
    data[offset(nested_data)] = ord("N")
    nested_victim = entry("nested-victim", nested_data, 1)
    legacy_offset = offset(legacy_dir)
    data[legacy_offset:legacy_offset + len(nested_victim)] = nested_victim
    files += old_dir
    for name in ("texfat-meta", "legacy-write", "legacy-resize"):
        record = entry(name, 0, 0)
        record[33] = 1
        pack_into("<H", record, 2, checksum(record[:2] + record[4:]))
        files += record
    assert len(files) < size
    data[offset(directory):offset(directory) + len(files)] = files
    data[first_file:first_file + 32] = data[bitmap_record:bitmap_record + 32]
    data[first_file + 1] = 1
    pack_into("<I", data, first_file + 20, alternate)
    for i in range(first_file + 32, root_offset + size, 32):
        data[i] = 1
    data[offset(stable_data)] = ord("S")
    stable = entry("stable-owner", stable_data, 1)
    stable_offset = first_file + 32
    assert (stable_offset - root_offset) % 512 + len(stable) + 64 <= 512
    data[stable_offset:stable_offset + len(stable)] = stable
    data[offset(victim_data)] = ord("V")
    victim = entry("stable-victim", victim_data, 1)
    victim_offset = stable_offset + len(stable) + 64
    assert (victim_offset - root_offset) % 512 + len(victim) <= 512
    data[victim_offset:victim_offset + len(victim)] = victim
    data[offset(replaced_data)] = ord("R")
    replaced = entry("stable-target", replaced_data, 1)
    replaced_offset = victim_offset + len(victim)
    assert (replaced_offset - root_offset) // 512 == (stable_offset - root_offset) // 512
    assert (replaced_offset - root_offset) % 512 + len(replaced) <= 512
    data[replaced_offset:replaced_offset + len(replaced)] = replaced

    boot_sum = 0
    for index, byte in enumerate(data[:11 * 512]):
        if index not in (106, 107, 112):
            boot_sum = ((boot_sum >> 1) + (boot_sum & 1) * (1 << 31) + byte) & 0xffffffff
    data[11 * 512:12 * 512] = boot_sum.to_bytes(4, "little") * 128
    data[12 * 512:24 * 512] = data[:12 * 512]
    return data


def texfat_change_times(volume):
    fat, length, heap, _, root = unpack_from("<5I", volume, 80)
    active = fat + (volume[106] & 1) * length
    cluster = unpack_from("<I", volume, active * 512 + root * 4)[0]
    size = 512 << volume[109]
    start = heap * 512 + (cluster - 2) * size
    found = set()
    offset = start
    ctime = b"\xe0\0" + bytes.fromhex("57d69a2c62a23e4593cc444350553201")
    # The legacy fixture's file entries and their replacements fit here.
    while offset < start + size and volume[offset] != 0:
        if volume[offset] != 0x85:
            offset += 32
            continue
        end = offset + 32 * (1 + volume[offset + 1])
        entries = range(offset + 64, end, 32)
        if any(volume[record:record + len(ctime)] == ctime for record in entries):
            name = b"".join(
                volume[record + 2:record + 32]
                for record in entries if volume[record] == 0xc1
            )
            found.add(name.decode("utf-16le").rstrip("\0"))
        offset = end
    return found


def gpt_regions(first, blocks, logical):
    table = bytearray(128 * 128)
    table_blocks = (len(table) + logical - 1) // logical
    last = first + blocks + table_blocks
    protective = bytearray(512)
    pack_into("<B3xII", protective, 450, 0xee, 1, min(last, 0xffffffff))
    protective[510:512] = b"\x55\xaa"
    regions = [(0, protective)]
    table[:16] = bytes.fromhex("a2a0d0ebe5b9334487c068b6b72699c7")
    table[16:32] = bytes(range(16))
    pack_into("<QQ", table, 32, first, first + blocks - 1)
    for header_lba, alternate, table_lba in ((1, last, 2), (last, 1, last - table_blocks)):
        header = bytearray(92)
        pack_into("<8sIIIIQQQQ", header, 0, b"EFI PART", 0x10000, len(header), 0, 0,
                  header_lba, alternate, 2 + table_blocks, first + blocks - 1)
        header[56:72] = bytes(range(16, 32))
        pack_into("<QIII", header, 72, table_lba, 128, 128, crc32(table))
        pack_into("<I", header, 16, crc32(header))
        regions.extend([(header_lba * logical, header), (table_lba * logical, table)])
    return (last + 1) * logical, regions


def partitioned(volume, scheme, units=1):
    logical = units * 512
    first = (1 << 20) // logical
    blocks = len(volume) // logical
    if scheme == "mbr":
        disk = bytearray((first + blocks) * logical)
        pack_into("<B3xII", disk, 450, 7, first, blocks)
    elif scheme == "logical-mbr":
        assert units == 1
        disk = bytearray((first + blocks) * logical)
        pack_into("<B3xII", disk, 450, 0x0f, 1, first + blocks - 1)
        pack_into("<B3xII", disk, 512 + 450, 7, first - 1, blocks)
        disk[1022:1024] = b"\x55\xaa"
    else:
        size, regions = gpt_regions(first, blocks, logical)
        disk = bytearray(size)
        for offset, data in regions:
            disk[offset:offset + len(data)] = data
    disk[510:512] = b"\x55\xaa"
    start = first * logical
    disk[start:start + len(volume)] = volume
    return disk, start


def check_created_partition(image, scheme, sector):
    assert image[510:512] == b"\x55\xaa"
    if scheme == "mbr":
        kind, first, blocks = unpack_from("<B3xII", image, 450)
        assert (kind, first, blocks) == (7, 2048, 16 * 2048)
        assert len(image) == (first + blocks) * 512
        return first * 512, (first + blocks) * 512

    last = len(image) // sector - 1
    assert unpack_from("<B3xII", image, 450) == (0xee, 1, last)
    entries = []
    guids = []
    for header_lba, alternate_lba in ((1, last), (last, 1)):
        begin = header_lba * sector
        header = bytearray(image[begin:begin + 92])
        assert header[:8] == b"EFI PART"
        assert unpack_from("<QQ", header, 24) == (header_lba, alternate_lba)
        assert unpack_from("<I", header, 12)[0] == len(header)
        expected = unpack_from("<I", header, 16)[0]
        pack_into("<I", header, 16, 0)
        assert crc32(header) == expected
        table, count, size, expected = unpack_from("<QIII", header, 72)
        assert (count, size) == (128, 128)
        assert table == (2 if header_lba == 1 else last - count * size // sector)
        data = image[table * sector:table * sector + count * size]
        assert crc32(data) == expected
        assert data[:16] == bytes.fromhex("a2a0d0ebe5b9334487c068b6b72699c7")
        disk_guid, partition_guid = header[56:72], data[16:32]
        assert any(disk_guid) and any(partition_guid) and disk_guid != partition_guid
        guids.append((disk_guid, partition_guid))
        entries.append(data)
    assert entries[0] == entries[1] and guids[0] == guids[1]
    first, end = unpack_from("<QQ", entries[0], 32)
    assert first * sector == 1 << 20
    assert (end + 1 - first) * sector == 16 << 20
    return first * sector, (end + 1) * sector


def check_partition_repairs(formatter, disk):
    volume = disk.read_bytes()
    shift, sectors_per_cluster = volume[108:110]
    _, _, heap, _, root = unpack_from("<5I", volume, 80)
    cluster_bytes = 1 << (shift + sectors_per_cluster)

    def offset(cluster):
        return (heap << shift) + (cluster - 2) * cluster_bytes

    root_offset = offset(root)
    entries = range(root_offset, root_offset + cluster_bytes, 32)
    bitmap = next(entry for entry in entries if volume[entry] == 0x81)
    hello = next(entry for entry in entries
                 if volume[entry] == 0x85 and volume[entry + 66:entry + 76] == b"h\0e\0l\0l\0o\0")
    hello_cluster = unpack_from("<I", volume, hello + 52)[0]
    bit = hello_cluster - 2
    bitmap_byte = offset(unpack_from("<I", volume, bitmap + 20)[0]) + bit // 8
    commands = ("repair-boot", "repair-metadata", "repair-bitmap")
    for scheme, units in (("mbr", 1), ("logical-mbr", 1), ("gpt", 1), ("gpt", 8)):
        expected, start = partitioned(volume, scheme, units)
        expected[start + 106] |= 2
        damaged = bytearray(expected)
        damaged[start + 106] &= ~2
        damaged[start + (2 << shift) + 42] ^= 1
        damaged[start + hello + 36] ^= 1
        damaged[start + bitmap_byte] &= ~(1 << (bit % 8))
        disk.write_bytes(damaged)
        for command in commands:
            run([formatter, command, str(disk)], check=True)
        assert disk.read_bytes() == expected, (scheme, units)

    damaged, _ = partitioned(volume, "gpt")
    damaged[512 + 16] ^= 1
    disk.write_bytes(damaged)
    for command in commands:
        result = run([formatter, command, str(disk)], capture_output=True)
        assert result.returncode != 0, result
        assert disk.read_bytes() == damaged, command


def check_gpt_recovery(formatter, disk):
    volume = disk.read_bytes()
    disk = disk.with_name("gpt-recovery.img")
    for units in (1, 8):
        original, _ = partitioned(volume, "gpt", units)
        logical = units * 512
        backup = len(original) - logical
        damaged = bytearray(original)
        damaged[2 * logical + 5] ^= 1
        disk.write_bytes(damaged)
        result = run([formatter, "repair-gpt", str(disk)], check=True, capture_output=True)
        assert result.stdout == b"Restored the primary GPT from the backup.\n", result
        assert disk.read_bytes() == original
        result = run([formatter, "repair-gpt", str(disk)], check=True, capture_output=True)
        assert result.stdout == b"Both GPT copies are already valid and agree.\n", result
        assert disk.read_bytes() == original
        damaged[backup + 16] ^= 1
        disk.write_bytes(damaged)
        result = run([formatter, "repair-gpt", str(disk)], capture_output=True)
        assert result.returncode != 0, result
        assert disk.read_bytes() == damaged

        overlap = bytearray(original)
        overlap[2 * logical + 5] ^= 1
        table, count, size = unpack_from("<QII", overlap, backup + 72)
        base = table * logical
        overlap[base + size:base + 2 * size] = overlap[base:base + size]
        overlap[base + size + 16] ^= 1
        pack_into("<I", overlap, backup + 88, crc32(overlap[base:base + count * size]))
        pack_into("<I", overlap, backup + 16, 0)
        pack_into("<I", overlap, backup + 16, crc32(overlap[backup:backup + 92]))
        disk.write_bytes(overlap)
        result = run([formatter, "repair-gpt", str(disk)], capture_output=True)
        assert result.returncode != 0, result
        assert disk.read_bytes() == overlap

        damaged_backup = bytearray(original)
        damaged_backup[backup + 16] ^= 1
        disk.write_bytes(damaged_backup)
        result = run([formatter, "repair-gpt", str(disk)], check=True, capture_output=True)
        assert result.stdout == b"Restored the backup GPT from the primary.\n", result
        assert disk.read_bytes() == original

        conflict = bytearray(original)
        table, count, size = unpack_from("<QII", conflict, backup + 72)
        base = table * logical
        conflict[base + 16] ^= 1
        pack_into("<I", conflict, backup + 88, crc32(conflict[base:base + count * size]))
        pack_into("<I", conflict, backup + 16, 0)
        pack_into("<I", conflict, backup + 16, crc32(conflict[backup:backup + 92]))
        disk.write_bytes(conflict)
        result = run([formatter, "repair-gpt", str(disk)], capture_output=True)
        assert result.returncode != 0 and b"--use-primary" in result.stderr, result
        assert disk.read_bytes() == conflict
        run([formatter, "repair-gpt", str(disk), "--use-primary"], check=True, capture_output=True)
        assert disk.read_bytes() == original


def check_orphan_recovery(formatter, disk):
    volume = disk.read_bytes()
    fat, fat_length, heap, clusters, root = unpack_from("<5I", volume, 80)
    active = volume[106] & 1
    fat += active * fat_length
    shift, cluster_shift = volume[108:110]
    cluster_bytes = 1 << (shift + cluster_shift)

    def cluster_offset(cluster):
        return (heap << shift) + (cluster - 2) * cluster_bytes

    root_offset = cluster_offset(root)
    root_records = range(root_offset, root_offset + cluster_bytes, 32)
    bitmap_record = next(offset for offset in root_records
                         if volume[offset] == 0x81 and volume[offset + 1] & 1 == active)
    bitmap = cluster_offset(unpack_from("<I", volume, bitmap_record + 20)[0])
    wrapped, start = partitioned(volume, "gpt")
    first = clusters - 2
    for index in range(4):
        cluster = first + index
        bit = cluster - 2
        byte = start + bitmap + bit // 8
        mask = 1 << (bit % 8)
        assert not wrapped[byte] & mask
        wrapped[byte] |= mask
        offset = start + cluster_offset(cluster)
        wrapped[offset:offset + cluster_bytes] = bytes([index + 17]) * cluster_bytes
    pack_into("<I", wrapped, start + (fat << shift) + (first + 2) * 4, 0xfffffff7)
    image = disk.with_name(disk.stem + "-orphan.img")
    destination = disk.with_name(disk.stem + "-recovered")
    image.write_bytes(wrapped)
    image.chmod(0o400)
    run([formatter, "recover-orphans", str(image), str(destination)], check=True)
    assert {file.name: file.read_bytes() for file in destination.iterdir()} == {
        f"clusters-{first:08X}-{first + 1:08X}.bin":
            bytes([17]) * cluster_bytes + bytes([18]) * cluster_bytes,
        f"clusters-{first + 3:08X}-{first + 3:08X}.bin": bytes([20]) * cluster_bytes,
    }
    assert image.read_bytes() == wrapped
    result = run([formatter, "recover-orphans", str(image), str(destination)], capture_output=True)
    assert result.returncode != 0, result
    assert image.read_bytes() == wrapped

    # A missing allocation for the root leaves no verified ownership scan.
    image.chmod(0o600)
    bit = root - 2
    wrapped[start + bitmap + bit // 8] &= ~(1 << (bit % 8))
    image.write_bytes(wrapped)
    refused = disk.with_name(disk.stem + "-refused")
    result = run([formatter, "recover-orphans", str(image), str(refused)], capture_output=True)
    assert result.returncode != 0 and not refused.exists(), result
    assert image.read_bytes() == wrapped


def check_unlinked_backing_recovery(formatter, disk):
    volume = bytearray(disk.read_bytes())
    fat, length, heap, _, root = unpack_from("<5I", volume, 80)
    active = fat + (volume[106] & 1) * length
    size = 512 << volume[109]

    def files(cluster):
        offsets = []
        while cluster != 0xffffffff:
            start = heap * 512 + (cluster - 2) * size
            offsets.extend(range(start, start + size, 32))
            cluster = unpack_from("<I", volume, active * 512 + cluster * 4)[0]
        entries = iter(offsets)
        for primary in entries:
            if volume[primary] == 0:
                break
            if volume[primary] != 0x85:
                continue
            records = [primary] + [next(entries) for _ in range(volume[primary + 1])]
            name = b"".join(volume[record + 2:record + 32] for record in records[2:]
                            if volume[record] == 0xc1)
            yield name.decode("utf-16le").rstrip("\0"), records

    dirs = dict(files(root))
    aliases = []
    for directory, name in (("texfat-created", "renamed"), ("legacy-dir", "moved-link")):
        stream = dirs[directory][1]
        cluster = unpack_from("<I", volume, stream + 20)[0]
        records = dict(files(cluster))[name]
        unix = next(record for record in records[2:]
                    if volume[record:record + 18] ==
                    bytes.fromhex("e000a533afa13e72474e827b9ca4117e2b99"))
        assert volume[unix + 19] & 7 == 2
        aliases.append((unpack_from("<Q", volume, unix + 20)[0], records))
    assert aliases[0][0] == aliases[1][0]
    inode = aliases[0][0]
    image = disk.with_name("unlinked-backing.img")
    recovered = disk.with_name("unlinked-backing")

    for count in range(3):
        if count:
            for record in aliases[count - 1][1]:
                volume[record] &= 0x7f
            volume[106] |= 2
        image.write_bytes(volume)
        run([formatter, "recover-links", str(image), str(recovered)], check=True)
        assert image.read_bytes() == volume
        if count < 2:
            assert not recovered.exists()
        else:
            assert {file.name: file.read_bytes() for file in recovered.iterdir()} == {
                f"inode-{inode:016X}.bin": b"new",
            }

    store = unpack_from("<I", volume, dirs["$DCPU32.LINKS"][1] + 20)[0]
    backing = dict(files(store))[f"{inode:016X}"][0]
    volume[backing + 2] ^= 1
    image.write_bytes(volume)
    refused = disk.with_name("unlinked-backing-refused")
    result = run([formatter, "recover-links", str(image), str(refused)], capture_output=True)
    assert result.returncode != 0 and not refused.exists(), result
    assert image.read_bytes() == volume


def check_sync_command(emulator, profile, disk, prefix, boot, text):
    cat = prefix + b"/bin/cat"
    saved = prefix + b"/sync-result"
    command = (b"{ " + cat + b" " + prefix + b"/hello >&3 && " + prefix +
               b"/bin/sync && pwd; read hold; } 3>" + saved)
    with Popen([emulator, "run", profile, "1000000000", "--ram-mib", GUEST_RAM_MIB,
                "--disk", str(disk), "--console"], stdin=PIPE, stdout=PIPE,
               stderr=PIPE, bufsize=0) as process:
        try:
            process.stdin.write(command + b"\n")
            output = bytearray()
            deadline = monotonic() + 15
            while b"\n/\n" not in output:
                ready, _, _ = select.select([process.stdout], [], [], max(0, deadline - monotonic()))
                assert ready, output
                chunk = os.read(process.stdout.fileno(), 4096)
                assert chunk, output
                output.extend(chunk)
        finally:
            process.kill()
            assert process.wait(timeout=5) == -signal.SIGKILL

    command = cat + b" " + saved
    result = boot(command + b"\nexit $?\n", "--disk-ro", profile)
    assert result.stdout == b"$ " + command + b"\n" + text + b"$ exit $?\nconsole: stopped\n", result
    run(["fsck.exfat", "-n", str(disk)], capture_output=True, check=True)


def stop_during_update(emulator, image, disk):
    with disk.open("rb", buffering=0) as backing, Popen(
        [emulator, "run", image, "1000000000", "--ram-mib", GUEST_RAM_MIB,
         "--rtc-us", "1700000000000000", "--disk", str(disk), "--console"],
        stdin=PIPE, stdout=PIPE, stderr=PIPE, bufsize=0,
    ) as process:
        try:
            process.stdin.write(b"/bin/cat /HELLO > /crash-test\n/bin/exfat-probe\n")
            ready = b"exFAT durable with fd open\n"
            output = bytearray()
            deadline = monotonic() + 12
            while ready not in output:
                readable, _, _ = select.select([process.stdout], [], [], max(0, deadline - monotonic()))
                assert readable, output
                chunk = os.read(process.stdout.fileno(), 4096)
                assert chunk, output
                output.extend(chunk)
            assert not os.pread(backing.fileno(), 1, 106)[0] & 2, output
            process.stdin.write(b"\n")
            deadline = monotonic() + 12
            while not os.pread(backing.fileno(), 1, 106)[0] & 2:
                assert monotonic() < deadline and process.poll() is None, output
                sleep(0.001)
            process.kill()
            assert process.wait(timeout=5) == -signal.SIGKILL
            assert os.pread(backing.fileno(), 1, 106)[0] & 2
        finally:
            if process.poll() is None:
                process.kill()


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("emulator")
parser.add_argument("image")
parser.add_argument("cat")
parser.add_argument("probe")
parser.add_argument("mounted", nargs="*", metavar="MOUNT_IMAGE_OR_FORMATTER")
parser.add_argument("--cp")
parser.add_argument("--sync", type=Path)
parser.add_argument("--touch", type=Path)
args = parser.parse_args()
emulator, image, cat, probe, mounted = args.emulator, args.image, args.cat, args.probe, args.mounted
copy_binary = args.cp
sync_binary = args.sync
with TemporaryDirectory() as directory:
    directory = Path(directory)
    if args.touch:
        check_touch_range(directory, emulator, image, args.touch)
        if copy_binary is not None:
            check_copy_times(directory, emulator, image, cat, copy_binary, args.touch)
    disk = directory / "root.img"
    events = directory / "uart.events"
    text = b"isolated exFAT POSIX read\n"
    programs = [("cat", Path(cat).read_bytes()), ("exfat-probe", Path(probe).read_bytes())]
    fixture(disk, programs, text)
    def boot(commands, mode, image_path=image, steps=55_000_000):
        events.write_text("".join(f"0 rx {byte}\n" for byte in commands))
        return run(
            [emulator, "run", image_path, str(steps), "--ram-mib", GUEST_RAM_MIB,
             "--rtc-us", "1700000000000000", mode, str(disk),
             "--events", str(events)], capture_output=True, check=True,
        )

    def check_read_times(prefix, profile, steps=55_000_000):
        for option, mode in [(b" --read-times", "--disk"), (b" --read-times-reopen", "--disk-ro")]:
            command = prefix + b"/bin/exfat-probe" + option
            before = disk.read_bytes() if mode == "--disk-ro" else None
            result = boot(command + b"\nexit $?\n", mode, profile, steps)
            assert result.stdout == (b"$ " + command + b"\nexFAT read timestamps ok\n"
                                     b"$ exit $?\nconsole: stopped\n"), result
            if before is not None:
                assert disk.read_bytes() == before

    def check_mapped_writeback(prefix, profile, option, steps=55_000_000):
        command = prefix + b"/bin/exfat-probe --map-write" + option
        events.write_text("".join(f"0 rx {byte}\n" for byte in command + b"\n"))
        result = run([emulator, "run", profile, str(steps), "--ram-mib", GUEST_RAM_MIB,
                      "--rtc-us", "1700000000000000", "--disk", str(disk), "--events", str(events)],
                     capture_output=True)
        assert result.returncode == 1 and b"Waiting " in result.stderr, result
        assert result.stdout == b"$ " + command + b"\nexFAT mapped writes durably synchronized\n", result
        command = prefix + b"/bin/exfat-probe --map-verify" + option
        result = boot(command + b"\nexit $?\n", "--disk-ro", profile, steps)
        assert result.stdout == (b"$ " + command + b"\nexFAT mapped contents survived reboot\n"
                                 b"$ exit $?\nconsole: stopped\n"), result

    regular_disk = disk
    disk = directory / "proc-overlay.img"
    fixture(disk, programs, text, proc_collision=True)
    commands = b"/bin/exfat-probe --proc\nexit $?\n"
    result = boot(commands, "--disk")
    assert result.stdout == (b"$ /bin/exfat-probe --proc\nexFAT /proc overlay ok\n"
                             b"$ exit $?\nconsole: stopped\n"), result
    if mounted:
        command = b"/storage/data/bin/cat /proc/1/status"
        result = boot(command + b"\nexit $?\n", "--disk-ro", mounted[0])
        assert b"\nPid:\t1\n" in result.stdout, result
        assert result.stdout.endswith(b"$ exit $?\nconsole: stopped\n"), result
    run(["fsck.exfat", "-n", str(disk)], capture_output=True, check=True)
    disk = regular_disk
    disk = directory / "deep-create.img"
    disk.write_bytes(regular_disk.read_bytes())
    deep_steps = 160_000_000
    result = boot(b": > /deep-create-probe\n/bin/exfat-probe\nexit $?\n", "--disk",
                  steps=deep_steps)
    assert result.stdout == (b"$ : > /deep-create-probe\n$ /bin/exfat-probe\n"
                             b"exFAT deep create ok\n$ exit $?\nconsole: stopped\n"), result
    run(["fsck.exfat", "-n", str(disk)], capture_output=True, check=True)
    if mounted:
        prefix, profile = b"/storage/data", mounted[0]
    else:
        prefix, profile = b"", image
    command = prefix + b"/bin/exfat-probe"
    result = boot(command + b"\nexit $?\n", "--disk-ro", profile, steps=deep_steps)
    assert result.stdout == (b"$ " + command + b"\nexFAT deep create ok\n"
                             b"$ exit $?\nconsole: stopped\n"), result
    result = boot(command + b"\nexit $?\n", "--disk", profile, steps=deep_steps)
    assert result.stdout == (b"$ " + command + b"\nexFAT deep unlink ok\n"
                             b"$ exit $?\nconsole: stopped\n"), result
    run(["fsck.exfat", "-n", str(disk)], capture_output=True, check=True)
    disk = regular_disk
    mapping_profiles = [(b"", image)]
    if mounted:
        mapping_profiles.append((b"/storage/data", mounted[0]))
    for prefix, profile in mapping_profiles:
        if sync_binary is not None:
            disk = directory / "sync-command.img"
            fixture(disk, [("cat", Path(cat).read_bytes()), ("sync", sync_binary.read_bytes())], text)
            check_sync_command(emulator, profile, disk, prefix, boot, text)
        disk = directory / "reservation.img"
        disk.write_bytes(regular_disk.read_bytes())
        for option, mode in [(b" --allocate", "--disk"), (b" --allocate-verify", "--disk-ro")]:
            command = prefix + b"/bin/exfat-probe" + option
            result = boot(command + b"\nexit $?\n", mode, profile)
            assert result.stdout == (b"$ " + command + b"\nexFAT reservation ok\n"
                                     b"$ exit $?\nconsole: stopped\n"), result
        run(["fsck.exfat", "-n", str(disk)], capture_output=True, check=True)
        disk = directory / "shared-mapping.img"
        disk.write_bytes(regular_disk.read_bytes())
        command = prefix + b"/bin/exfat-probe --map"
        result = boot(command + b"\nexit $?\n", "--disk", profile)
        assert result.stdout == (b"$ " + command + b"\nexFAT coherent shared mappings ok\n"
                                 b"$ exit $?\nconsole: stopped\n"), result
        run(["fsck.exfat", "-n", str(disk)], capture_output=True, check=True)
        mapped_volume = disk.read_bytes()
        for option in (b"", b" fdatasync", b" rsync-data", b" rsync-file", b" sync",
                       b" worker-fsync", b" worker-fdatasync", b" worker-sync", b" worker-msync"):
            disk.write_bytes(mapped_volume)
            check_mapped_writeback(prefix, profile, option)
            run(["fsck.exfat", "-n", str(disk)], capture_output=True, check=True)
        disk = directory / "dir-times.img"
        disk.write_bytes(regular_disk.read_bytes())
        command = prefix + b"/bin/exfat-probe --dir-times"
        result = boot(command + b"\nexit $?\n", "--disk", profile)
        assert result.stdout == (b"$ " + command + b"\nexFAT directory timestamps ok\n"
                                 b"$ exit $?\nconsole: stopped\n"), result
        run(["fsck.exfat", "-n", str(disk)], capture_output=True, check=True)
        disk = directory / "link-times.img"
        disk.write_bytes(regular_disk.read_bytes())
        command = prefix + b"/bin/exfat-probe --link-times"
        result = boot(command + b"\nexit $?\n", "--disk", profile)
        assert result.stdout == (b"$ " + command + b"\nexFAT link timestamps ok\n"
                                 b"$ exit $?\nconsole: stopped\n"), result
        run(["fsck.exfat", "-n", str(disk)], capture_output=True, check=True)
        disk = directory / "seek-regions.img"
        disk.write_bytes(regular_disk.read_bytes())
        command = prefix + b"/bin/exfat-probe --seek-regions"
        result = boot(command + b"\nexit $?\n", "--disk", profile)
        assert result.stdout == (b"$ " + command + b"\nexFAT seek regions ok\n"
                                 b"$ exit $?\nconsole: stopped\n"), result
        run(["fsck.exfat", "-n", str(disk)], capture_output=True, check=True)
        disk = directory / "read-times.img"
        disk.write_bytes(regular_disk.read_bytes())
        check_read_times(prefix, profile)
        run(["fsck.exfat", "-n", str(disk)], capture_output=True, check=True)
        disk = directory / "persistent-fifo.img"
        disk.write_bytes(regular_disk.read_bytes())
        for option, mode in [(b" --fifo-create", "--disk"), (b" --fifo-reopen", "--disk-ro")]:
            command = prefix + b"/bin/exfat-probe" + option
            result = boot(command + b"\nexit $?\n", mode, profile)
            assert result.stdout == (b"$ " + command + b"\nexFAT FIFO ok\n"
                                     b"$ exit $?\nconsole: stopped\n"), result
            run(["fsck.exfat", "-n", str(disk)], capture_output=True, check=True)
    if copy_binary is not None:
        for prefix, profile in mapping_profiles:
            disk = directory / "persistent-socket.img"
            cp = prefix + b"/bin/cp"
            probe_cmd = prefix + b"/bin/exfat-probe"
            fixture(disk, programs + [("cp", Path(copy_binary).read_bytes())], text)
            for command, output, mode in [
                (probe_cmd + b" --socket-source", b"exFAT special nodes ok\n", "--disk"),
                (cp + b" -Rp " + prefix + b"/socket-source " + prefix + b"/socket-copy", b"", "--disk"),
                (probe_cmd + b" --socket-link", b"exFAT special nodes ok\n", "--disk"),
                (probe_cmd + b" --socket-reopen", b"exFAT special nodes ok\n", "--disk-ro"),
            ]:
                before = disk.read_bytes() if mode == "--disk-ro" else None
                result = boot(command + b"\nexit $?\n", mode, profile)
                assert result.stdout == b"$ " + command + b"\n" + output + b"$ exit $?\nconsole: stopped\n", result
                if before is not None:
                    assert disk.read_bytes() == before
            run(["fsck.exfat", "-n", str(disk)], capture_output=True, check=True)

            disk = directory / "sparse-copy.img"
            probe_cmd = prefix + b"/bin/exfat-probe"
            cp = prefix + b"/bin/cp"
            commands = [
                (probe_cmd + b" --copy-source", b"exFAT sparse copy ok\n"),
                (prefix + b"/bin/cat " + prefix + b"/hello >" + prefix + b"/sparse-copy", b""),
                (cp + b" -p " + prefix + b"/sparse " + prefix + b"/sparse-copy", b""),
                (cp + b" " + prefix + b"/all-hole " + prefix + b"/all-hole-copy", b""),
            ]
            if not prefix:
                commands.append((cp + b" /proc/1/status /tmp/proc-copy", b""))
            commands.append((probe_cmd + b" --copy-check", b"exFAT sparse copy ok\n"))
            script = b"".join(command + b"\n" for command, _ in commands)
            fixture(disk, programs + [
                ("cp", Path(copy_binary).read_bytes()), ("copy-checks", script),
            ], text)
            command = b". " + prefix + b"/bin/copy-checks"
            expected = b"$ " + command + b"\n" + b"".join(output for _, output in commands)
            result = boot(command + b"\nexit $?\n", "--disk", profile)
            assert result.stdout == expected + b"$ exit $?\nconsole: stopped\n", result
            run(["fsck.exfat", "-n", str(disk)], capture_output=True, check=True)
    disk = regular_disk

    if len(mounted) > 1:
        regular_disk = disk
        disk = directory / "nested-texfat-growth.img"
        old_offset, old = nested_texfat_growth_fixture(disk, mounted[1])
        long_name = b"x" * 255
        assignment = b"part=" + long_name[:51] + b"\n"
        path = b"/legacy/" + b"$part" * 5
        result = boot(assignment + b"cd /legacy\npwd > " + path + b"\nexit $?\n", "--disk")
        assert b"cannot open output" not in result.stdout, result
        result = boot(assignment + b'read saved < ' + path + b'\ncd "$saved" && pwd\nexit $?\n',
                      "--disk-ro")
        assert b"\n/legacy\n" in result.stdout, result
        after = disk.read_bytes()
        assert after[old_offset:old_offset + len(old)] == old
        assert long_name[:15].decode().encode("utf-16le") in after, result
        run([mounted[1], "repair-clean", str(disk)], check=True, capture_output=True)
        disk = regular_disk

    if len(mounted) > 1:
        regular_disk = disk
        disk = directory / "wide-gpt.img"
        volume = regular_disk.read_bytes()
        first = (1 << 32) + 2048
        size, regions = gpt_regions(first, len(volume) // 512, 512)
        with disk.open("wb") as image_file:
            image_file.truncate(size)
            for offset, data in regions:
                image_file.seek(offset)
                image_file.write(data)
            image_file.seek(first * 512)
            image_file.write(volume)
        result = boot(b"/bin/cat /hello > /wide-copy\nexit $?\n", "--disk")
        assert b"cannot open" not in result.stdout, result
        result = boot(b"/bin/cat /wide-copy\nexit $?\n", "--disk-ro")
        assert text in result.stdout, result
        with disk.open("r+b") as image_file:
            image_file.seek(512)
            image_file.write(bytes(512))
        run([mounted[1], "repair-gpt", str(disk)], check=True, capture_output=True)
        result = boot(b"/bin/cat /wide-copy\nexit $?\n", "--disk-ro")
        assert text in result.stdout, result

        formatted = directory / "wide-formatted.img"
        run([mounted[1], "new", str(formatted), "2097153", "WIDE",
             "--partition-table", "gpt", "--cluster-size", "4194304"], check=True)
        with formatted.open("rb") as image_file:
            assert unpack_from("<I", image_file.read(512), 458)[0] == 0xffffffff
        result = run([mounted[1], "label", str(formatted)], capture_output=True, check=True)
        assert result.stdout == b"WIDE\n", result
        disk = regular_disk

    result = boot(b"/bin/exfat-probe\n/bin/cat /HELLO > /copy\nexit $?\n", "--disk")
    assert result.stdout == (
        b"$ /bin/exfat-probe\nexFAT POSIX descriptors and namespace ok\n"
        b"$ /bin/cat /HELLO > /copy\n$ exit $?\nconsole: stopped\n"
    ), result
    run(["fsck.exfat", "-n", str(disk)], capture_output=True, check=True)
    result = boot(b"/bin/exfat-probe\n/bin/cat /persistent-link\n/bin/cat /COPY\nexit $?\n", "--disk-ro")
    assert result.stdout == (
        b"$ /bin/exfat-probe\nexFAT statvfs read-only ok\n"
        b"$ /bin/cat /persistent-link\n" + text
        + b"$ /bin/cat /COPY\n" + text + b"$ exit $?\nconsole: stopped\n"
    ), result

    volume = disk.read_bytes()
    for scheme, units in (("mbr", 1), ("gpt", 1), ("gpt", 8)):
        wrapped, start = partitioned(volume, scheme, units)
        disk.write_bytes(wrapped)
        result = boot(b"/bin/cat /COPY > /partition-copy\nexit $?\n", "--disk")
        assert result.stdout == (
            b"$ /bin/cat /COPY > /partition-copy\n$ exit $?\nconsole: stopped\n"
        ), result
        modified = disk.read_bytes()
        end = start + len(volume)
        assert modified[:start] == wrapped[:start]
        assert modified[end:] == wrapped[end:]
        extracted = directory / "partition.img"
        extracted.write_bytes(modified[start:end])
        run(["fsck.exfat", "-n", str(extracted)], capture_output=True, check=True)
        result = boot(b"/bin/cat /partition-copy\nexit $?\n", "--disk-ro")
        assert result.stdout == (
            b"$ /bin/cat /partition-copy\n" + text + b"$ exit $?\nconsole: stopped\n"
        ), result

    wrapped, _ = partitioned(volume, "gpt")
    wrapped[512 + 16] ^= 1  # Primary header CRC. Backup discovery must still work.
    disk.write_bytes(wrapped)
    result = boot(b"/bin/cat /COPY\nexit $?\n", "--disk")
    assert result.stdout == b"$ /bin/cat /COPY\n" + text + b"$ exit $?\nconsole: stopped\n", result
    result = boot(b"/bin/cat /COPY > /refused\nexit $?\n", "--disk")
    assert b"cannot open output" in result.stdout, result
    assert disk.read_bytes() == wrapped
    result = boot(b"/bin/exfat-probe\nexit $?\n", "--disk")
    assert b"exFAT statvfs read-only ok\n" in result.stdout, result
    if len(mounted) > 1:
        run([mounted[1], "repair-gpt", str(disk)], check=True, capture_output=True)
        result = boot(b"/bin/cat /COPY > /after-gpt-repair\nexit $?\n", "--disk")
        assert result.stdout == (
            b"$ /bin/cat /COPY > /after-gpt-repair\n$ exit $?\nconsole: stopped\n"
        ), result
        result = boot(b"/bin/cat /after-gpt-repair\nexit $?\n", "--disk-ro")
        assert result.stdout == (
            b"$ /bin/cat /after-gpt-repair\n" + text + b"$ exit $?\nconsole: stopped\n"
        ), result
        repaired = bytearray(disk.read_bytes())
        repaired[-512 + 16] ^= 1
        disk.write_bytes(repaired)
        result = run([mounted[1], "repair-gpt", str(disk)], check=True, capture_output=True)
        assert result.stdout == b"Restored the backup GPT from the primary.\n", result
        repaired = bytearray(disk.read_bytes())
        repaired[512 + 16] ^= 1
        disk.write_bytes(repaired)
        result = boot(b"/bin/cat /after-gpt-repair\nexit $?\n", "--disk-ro")
        assert result.stdout == (
            b"$ /bin/cat /after-gpt-repair\n" + text + b"$ exit $?\nconsole: stopped\n"
        ), result
        assert disk.read_bytes() == repaired

    disk.write_bytes(volume)
    stop_during_update(emulator, image, disk)
    run(["fsck.exfat", "-n", str(disk)], capture_output=True, check=True)
    result = boot(b"/bin/cat /durable\n/bin/exfat-probe\nexit $?\n", "--disk")
    assert b"durable before crash\n" in result.stdout, result
    assert b"exFAT statvfs read-only ok\n" in result.stdout, result

    if mounted:
        disk.write_bytes(volume)
        result = boot(b"/storage/data/bin/exfat-probe\nexit $?\n", "--disk", mounted[0])
        assert result.stdout == (
            b"$ /storage/data/bin/exfat-probe\nexFAT nested mount ok\n"
            b"$ exit $?\nconsole: stopped\n"
        ), result
        result = boot(b"/storage/data/bin/cat /storage/data/mount-write\nexit $?\n", "--disk-ro", mounted[0])
        assert result.stdout == (
            b"$ /storage/data/bin/cat /storage/data/mount-write\nmounted exFAT write\n"
            b"$ exit $?\nconsole: stopped\n"
        ), result
        run(["fsck.exfat", "-n", str(disk)], capture_output=True, check=True)

    fixture(disk, [("exfat-probe", Path(probe).read_bytes())], text)
    disk.write_bytes(texfat_metadata_fixture(disk.read_bytes()))
    texfat_disk = disk
    disk = directory / "texfat-read-times.img"
    disk.write_bytes(texfat_disk.read_bytes())
    check_read_times(b"", image, steps=100_000_000)
    disk = texfat_disk
    if len(mounted) > 1:
        clean = disk.read_bytes()
        heap, _, root = unpack_from("<III", clean, 88)
        root_offset = heap * 512 + (root - 2) * (512 << clean[109])
        primary = next(offset for offset in range(root_offset, root_offset + 512, 32)
                       if clean[offset] == 0x85)
        damaged = bytearray(clean)
        damaged[primary + 36] ^= 1
        disk.write_bytes(damaged)
        result = run([mounted[1], "repair-metadata", str(disk)], check=True, capture_output=True)
        assert result.stdout == b"Repaired FAT tails and name hashes: 1\n", result
        assert disk.read_bytes() == clean
    legacy = {"hello", "legacy-write", "legacy-resize"}
    assert legacy.isdisjoint(texfat_change_times(disk.read_bytes()))
    for mode in ("--disk", "--disk-ro"):
        result = boot(b"/bin/exfat-probe\nexit $?\n", mode, steps=200_000_000)
        assert result.stdout == (
            b"$ /bin/exfat-probe\nTexFAT POSIX namespace, writes and metadata ok\n"
            b"$ exit $?\nconsole: stopped\n"
        ), result
        assert legacy <= texfat_change_times(disk.read_bytes())

    regular_disk = disk
    disk = directory / "shared-texfat.img"
    disk.write_bytes(regular_disk.read_bytes())
    check_mapped_writeback(b"", image, b"", steps=200_000_000)
    if len(mounted) > 1:
        run([mounted[1], "repair-clean", str(disk)], check=True, capture_output=True)
    disk = regular_disk

    if len(mounted) > 1:
        check_unlinked_backing_recovery(mounted[1], disk)
        clean = disk.read_bytes()
        dirty = bytearray(clean)
        dirty[106] |= 2
        disk.write_bytes(dirty)
        result = run([mounted[1], "repair-links", str(disk)], check=True, capture_output=True)
        assert result.stdout == b"Repaired hard link counts: 0\n", result
        assert disk.read_bytes() == dirty
        run([mounted[1], "repair-clean", str(disk)], check=True, capture_output=True)
        assert disk.read_bytes() == clean

        disk = directory / "new-texfat.img"
        run([mounted[1], "new-texfat", str(disk), "16", "DCPU32"], check=True)
        with disk.open("r+b") as image_file:
            image_file.write(bytes(512))
        run([mounted[1], "repair-boot", str(disk)], check=True, capture_output=True)
        assert disk.read_bytes()[106] & 3 == 2
        run([mounted[1], "repair-clean", str(disk)], check=True, capture_output=True)
        legacy = bytearray(disk.read_bytes())
        fat, _, heap, _, root = unpack_from("<5I", legacy, 80)
        size = 512 << legacy[109]
        root_offset = heap * 512 + (root - 2) * size
        next_root = unpack_from("<I", legacy, fat * 512 + root * 4)[0]
        legacy[root_offset + 128] = 0
        legacy[root_offset + 160] = 0xff
        legacy[heap * 512 + (next_root - 2) * size] = 0xff
        disk.write_bytes(legacy)
        result = boot(b"pwd > /formatted\nexit $?\n", "--disk")
        assert result.stdout == (
            b"$ pwd > /formatted\n$ exit $?\nconsole: stopped\n"
        ), result
        damaged = bytearray(disk.read_bytes())
        active = damaged[106] & 1
        damaged[12 * 512 + 106] = active ^ 1
        damaged[2 * 512 + 42] ^= 1
        damaged, start = partitioned(damaged, "gpt")
        disk.write_bytes(damaged)
        run([mounted[1], "repair-boot", str(disk)], check=True, capture_output=True)
        repaired = disk.read_bytes()
        assert repaired[start + 106] & 3 == active | 2
        assert repaired[start + 512:start + 12 * 512] == repaired[start + 13 * 512:start + 24 * 512]
        assert repaired[:start] == damaged[:start]
        assert repaired[start + 12 * 512:] == damaged[start + 12 * 512:]
        commands = b'read saved < /formatted && test "$saved" = / && pwd\nexit $?\n'
        result = boot(commands, "--disk-ro")
        assert result.stdout == (
            b"$ " + commands.splitlines()[0] + b"\n/\n$ exit $?\nconsole: stopped\n"
        ), result
        run([mounted[1], "repair-clean", str(disk)], check=True, capture_output=True)
        clean = bytearray(repaired)
        clean[start + 106] &= ~2
        assert disk.read_bytes() == clean
        broken_backup = bytearray(clean)
        broken_backup[start + 14 * 512 + 42] ^= 1
        disk.write_bytes(broken_backup)
        result = run([mounted[1], "repair-boot", str(disk)], check=True, capture_output=True)
        assert result.stdout == b"Restored backup boot region.\n", result
        clean[start + 12 * 512 + 106] = 0
        clean[start + 12 * 512 + 112] = 255
        assert disk.read_bytes() == clean
        result = boot(b"pwd > /writable-again\nexit $?\n", "--disk")
        assert result.stdout == b"$ pwd > /writable-again\n$ exit $?\nconsole: stopped\n", result
        result = boot(commands.replace(b"/formatted", b"/writable-again"), "--disk-ro")
        assert b"\n/\n" in result.stdout, result

        fixture(disk, [("cat", Path(cat).read_bytes())], text)
        check_orphan_recovery(mounted[1], disk)
        check_gpt_recovery(mounted[1], disk)
        check_partition_repairs(mounted[1], disk)
        texfat_orphans = directory / "texfat-source.img"
        run([mounted[1], "new-texfat", str(texfat_orphans), "16", "DCPU32"], check=True)
        with texfat_orphans.open("r+b") as image_file:
            image_file.seek(106)
            image_file.write(b"\x03")
        check_orphan_recovery(mounted[1], texfat_orphans)

        for command in ("new", "new-texfat"):
            for sector, cluster in ((4096, None), (512, 512), (4096, 16384)):
                disk = directory / f"{command}-{sector}-{cluster}.img"
                options = ["--sector-size", str(sector)]
                if cluster is not None:
                    options = ["--cluster-size", str(cluster)] + options
                run([mounted[1], command, str(disk), "16", *options], check=True)
                result = boot(b"pwd > /geometry\nexit $?\n", "--disk")
                assert result.stdout == b"$ pwd > /geometry\n$ exit $?\nconsole: stopped\n", result
                result = boot(commands.replace(b"/formatted", b"/geometry"), "--disk-ro")
                assert b"\n/\n" in result.stdout, result
                if command == "new":
                    run(["fsck.exfat", "-n", str(disk)], capture_output=True, check=True)

            for scheme, sector in (("mbr", 512), ("gpt", 4096)):
                disk = directory / f"{command}-{scheme}.img"
                run([mounted[1], command, str(disk), "16", "DCPU32",
                     "--partition-table", scheme, "--sector-size", str(sector)], check=True)
                result = run([mounted[1], "label", str(disk)], check=True, capture_output=True)
                assert result.stdout == b"DCPU32\n", result
                healthy = disk.read_bytes()
                start, end = check_created_partition(healthy, scheme, sector)
                heap, _, root = unpack_from("<III", healthy, start + 88)
                cluster_sectors = 1 << healthy[start + 109]
                root_offset = start + (heap + (root - 2) * cluster_sectors) * sector
                label_offset = root_offset + (healthy[start + 110] + 1) * 32
                assert healthy[label_offset] == 0x83

                damaged = bytearray(healthy)
                damaged[start + 106] |= 2
                damaged[label_offset + 1] = 12
                disk.write_bytes(damaged)
                result = run([mounted[1], "repair-clean", str(disk)], capture_output=True)
                assert result.returncode != 0 and disk.read_bytes() == damaged, result

                ambiguous = bytearray(damaged)
                ambiguous[label_offset + 32:label_offset + 64] = healthy[label_offset:label_offset + 32]
                disk.write_bytes(ambiguous)
                result = run([mounted[1], "repair-label", str(disk), "DCPU32"], capture_output=True)
                assert result.returncode != 0 and disk.read_bytes() == ambiguous, result

                disk.write_bytes(damaged)
                run([mounted[1], "repair-label", str(disk), "DCPU32"], check=True)
                damaged[label_offset + 1] = healthy[label_offset + 1]
                assert disk.read_bytes() == damaged
                run([mounted[1], "repair-clean", str(disk)], check=True, capture_output=True)
                assert disk.read_bytes() == healthy

                run([mounted[1], "label", str(disk), "Диск😀"], check=True)
                result = run([mounted[1], "label", str(disk)], check=True, capture_output=True)
                assert result.stdout == "Диск😀\n".encode(), result
                run([mounted[1], "label", str(disk), ""], check=True)
                result = run([mounted[1], "label", str(disk)], check=True, capture_output=True)
                assert result.stdout == b"\n", result
                original = disk.read_bytes()
                assert unpack_from("<Q", original, start + 64)[0] == start // sector
                result = boot(b"pwd > /partitioned\nexit $?\n", "--disk")
                assert result.stdout == b"$ pwd > /partitioned\n$ exit $?\nconsole: stopped\n", result
                modified = disk.read_bytes()
                assert modified[:start] == original[:start]
                assert modified[end:] == original[end:]
                result = boot(commands.replace(b"/formatted", b"/partitioned"), "--disk-ro")
                assert b"\n/\n" in result.stdout, result
                if command == "new":
                    inspection = directory / "created-partition.img"
                    inspection.write_bytes(modified[start:end])
                    run(["fsck.exfat", "-n", str(inspection)], capture_output=True, check=True)


print("exFAT raw/MBR/GPT roots, statvfs, partition-bounded writes, recovery and forced stop passed")
