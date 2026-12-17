"""Small format fixtures. No vendor images or hardware required."""
import struct
import unittest

from tb128fu import boot_tree, overlays


def fdt(value):
    return struct.pack(">II", 0xD00DFEED, 40) + bytes([value]) * 32


class ImageTests(unittest.TestCase):
    def setUp(self):
        self.boot = bytearray(4 * 4096)
        self.boot[:8] = b"ANDROID!"
        struct.pack_into("<9I", self.boot, 8, 4097, 0, 1, 0, 0, 0, 0, 4096, 2)
        struct.pack_into("<IQII", self.boot, 1632, 0, 0, 1660, 80)
        self.boot.extend(fdt(1) + fdt(2))
        self.table = bytearray(struct.pack(">8I", 0xD7B7AB1E, 104, 32, 32, 1, 32, 4096, 0))
        self.table.extend(struct.pack(">II24x", 40, 64) + fdt(3))

    def test_alignment_and_index(self):
        self.assertEqual(boot_tree(self.boot, 1), fdt(2))
        self.assertEqual(list(overlays(self.table)), [(0, fdt(3))])

    def test_invalid_base(self):
        with self.assertRaises(ValueError):
            boot_tree(self.boot, 2)
        with self.assertRaises(ValueError):
            boot_tree(self.boot[:-1], 0)
        struct.pack_into(">I", self.boot, len(self.boot) - 36, 0)
        with self.assertRaises(ValueError):
            boot_tree(self.boot, 0)

    def test_overlay_bounds(self):
        for offset, value in [(0, 0), (28, 1), (36, 32), (36, 65), (68, 41)]:
            data = self.table.copy()
            struct.pack_into(">I", data, offset, value)
            with self.subTest(offset=offset, value=value), self.assertRaises(ValueError):
                list(overlays(data))


if __name__ == "__main__":
    unittest.main()
