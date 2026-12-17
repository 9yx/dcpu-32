"""Offline cross-check of Android v0 overlays against a TB128FU hardware snapshot."""
import argparse
from pathlib import Path
import re
import struct
import subprocess
import tempfile


def boot_tree(data, index):
    """Select a concatenated DTB from a v2 boot image without loading its kernel."""
    if len(data) < 1660 or data[:8] != b"ANDROID!":
        raise ValueError("invalid boot header")
    kernel, _, ramdisk, _, second, _, _, page, version = struct.unpack_from("<9I", data, 8)
    recovery, _, header, size = struct.unpack_from("<IQII", data, 1632)
    if version != 2 or header != 1660 or page != 4096 or recovery:
        raise ValueError("expected TB128FU v2 layout without recovery DTBO")
    start = page + sum((n + page - 1) // page * page for n in (kernel, ramdisk, second))
    end = start + size
    if end > len(data):
        raise ValueError("truncated DTB section")
    selected = None
    count = 0
    while start < end:
        if end - start < 40:
            raise ValueError("truncated FDT header")
        tag, length = struct.unpack_from(">II", data, start)
        if tag != 0xD00DFEED or not 40 <= length <= end - start:
            raise ValueError("invalid DTB extent")
        if count == index:
            selected = data[start:start + length]
        start += length
        count += 1
    if selected is None:
        raise ValueError("missing DTB index")
    return selected


def overlays(data):
    if len(data) < 32:
        raise ValueError("short DT table")
    magic, size, header, stride, count, offset, _, version = struct.unpack_from(">8I", data)
    if (magic != 0xD7B7AB1E or version != 0 or header != 32 or stride != 32
            or not count or offset < header or offset + count * stride > size or size > len(data)):
        raise ValueError("invalid or unsupported DT table")
    for index in range(count):
        length, start = struct.unpack_from(">II", data, offset + index * stride)
        if length < 40 or start < offset + count * stride or start + length > size:
            raise ValueError(f"overlay {index} outside payload")
        tag, total = struct.unpack_from(">II", data, start)
        if tag != 0xD00DFEED or not 40 <= total <= length:
            raise ValueError(f"invalid FDT header at overlay {index}")
        yield index, data[start:start + total]


def cells(tree, node, key):
    raw = subprocess.check_output(["fdtget", "-tx", tree, node, key], text=True)
    return [int(word, 16) for word in raw.split()]


def observed(snapshot):
    board = (snapshot / "board.txt").read_text()
    buses = (snapshot / "buses.txt").read_text()
    interrupts = (snapshot / "interrupts.txt").read_text()

    def match(pattern, text):
        result = re.search(pattern, text, re.MULTILINE)
        if not result:
            raise ValueError(f"missing hardware evidence for {pattern}")
        return result.groups()

    match(r"^ro.product.model=Lenovo TB128FU$", board)
    soc, = match(r"^/sys/devices/soc0/soc_id=(\d+)$", board)
    width, height = match(r"^Physical size: (\d+)x(\d+)$", board)
    gpio, = match(r"msmgpio +([0-9]+) +Edge +himax_ts$", interrupts)
    cs, spi = match(r"/himax_ts/spi0\.([0-9]+) -> .*/soc/([a-f0-9]+)\.spi/", buses)
    ufs, = match(r"/ufshcd-qcom/([a-f0-9]+)\.ufshc ->", buses)
    dsi, = match(r"/drm_dsi_ctrl/([a-f0-9]+)\.qcom,mdss_dsi0_ctrl ->", buses)
    index, = match(r"^ro.boot.dtb_idx=(\d+)$", board)
    return int(index), int(soc), {
        "spi": int(spi, 16), "cs": int(cs), "gpio": int(gpio),
        "display": [0, int(width), 0, int(height)], "ufs": int(ufs, 16), "dsi": int(dsi, 16),
    }


def compare(boot, table, snapshot, output):
    index_dtb, soc, expected = observed(snapshot)
    selected = boot_tree(boot.read_bytes(), index_dtb)
    entries = list(overlays(table.read_bytes()))
    matches = {}
    with tempfile.TemporaryDirectory() as work:
        base = Path(work) / "base.dtb"
        base.write_bytes(selected)
        if soc not in cells(base, "/", "qcom,msm-id")[::2]:
            raise ValueError("SoC mismatch in base tree")
        overlay = Path(work) / "overlay.dtbo"
        tree = Path(work) / "merged.dtb"
        for index, blob in entries:
            if b"himax,hxcommon\0" not in blob:
                continue
            overlay.write_bytes(blob)
            ids = cells(overlay, "/", "qcom,msm-id")[::2]
            if soc not in ids:
                continue
            subprocess.run(["fdtoverlay", "-i", base, "-o", tree, overlay], check=True)
            bus = f"/soc/spi@{expected['spi']:x}"
            touch = f"{bus}/himax_ts@{expected['cs']:x}"
            values = {
                "spi": cells(tree, bus, "reg")[0],
                "cs": cells(tree, touch, "reg")[0],
                "gpio": cells(tree, touch, "himax,irq-gpio")[1],
                "display": cells(tree, touch, "himax,display-coords"),
                "ufs": cells(tree, f"/soc/ufshc@{expected['ufs']:x}", "reg")[0],
                "dsi": cells(tree, "/soc/qcom,mdss_dsi0_ctrl", "reg")[0],
            }
            if values == expected:
                matches[index] = tree.read_bytes()
    if matches:
        output.mkdir()
        (output / "base.dtb").write_bytes(selected)
        for index, data in matches.items():
            (output / f"candidate-{index}.dtb").write_bytes(data)
    print(f"{len(entries)} entries, matching hardware fields: {list(matches)}. Reference only.")
    return list(matches)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("boot", "table", "snapshot", "output"):
        parser.add_argument(name, type=Path)
    if not compare(**vars(parser.parse_args())):
        raise SystemExit("no match")
