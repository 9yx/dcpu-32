import ctypes
import hmac
import struct
import subprocess
from pathlib import Path
import tablet_update as updater
import unittest
from unittest.mock import patch

import usb_debug as client


class HostTest(unittest.TestCase):
    def test_follow_cursor_and_filter_controls(self):
        def fake(fd, cmd):
            self.assertEqual((cmd.type, cmd.request, cmd.length), (192, 81, 64))
            cursor = cmd.value | cmd.index << 16
            data = {65535: b"u" * 52, 65587: b"\x1bname\n"}[cursor]
            reply = b"DC32" + cursor.to_bytes(4, "little") + data
            ctypes.memmove(cmd.data, reply, len(reply))
            return len(reply)

        with patch.object(client, "transfer", fake), patch.object(client.os, "write") as out:
            self.assertEqual(client.drain(10, 65535), 65593)
            self.assertEqual(out.call_args.args[1], b"name\n")

    def test_wrong_device(self):
        with patch.object(client, "transfer", return_value=8):
            with self.assertRaises(SystemExit):
                client.drain(10, 0)


    def test_pairing_challenge(self):
        challenge = b"DCM2" + bytes([0x33])*16
        status = struct.pack("<4sBBBB8sQ", b"DCM2", 1, 0, 1, 0, challenge[4:12], 1)
        with patch.object(client, "receive", side_effect=[challenge, status]), patch.object(client, "send") as send:
            key = bytes([0x55])*32
            client.pair(10, key)
            proof = hmac.digest(key, b"DC32-USB-v2" + challenge[4:], "sha256")[:16]
            self.assertEqual([x.args for x in send.call_args_list],
                             [(10, 0x54, word, i) for i, word in enumerate(struct.unpack("<8H", proof))])

    def test_reboot_back_to_monitor_stops_before_flash(self):
        port = Path("3-3")
        with patch.object(updater, "payload", return_value=(b"test", bytes(8))), \
             patch.object(updater, "one_port", return_value=port), \
             patch.object(updater, "connect"), patch.object(updater, "describe"), \
             patch.object(updater, "control") as control, patch.object(updater, "flash") as flash, \
             patch.object(updater, "usb_id", side_effect=["1209:0001", None, "1209:0001"]), \
             patch.object(updater.time, "sleep"), patch.dict(updater.os.environ, FASTBOOT=updater.sys.executable), \
             patch.object(updater, "OUT", None):
            with self.assertRaisesRegex(ValueError, "Monitor returned"):
                updater.update()
            self.assertEqual(control.call_args.args[1], "bootloader")
            flash.assert_not_called()

    def test_refuse_wrong_slot_and_snapshot(self):
        for fault in ("current-slot", "snapshot-update-status", "partition-size:boot_b", "product"):
            values = {"product":"TB128FU", "is-userspace":"yes", "current-slot":"b",
                      "unlocked":"yes", "slot-successful:a":"yes", "slot-unbootable:a":"no",
                      "snapshot-update-status":"none", "partition-size:boot_b":"0x6000000"}
            values[fault] = "unexpected"
            def fake(command, **kwargs):
                self.assertEqual(command[3], "getvar")
                name = command[4]
                return subprocess.CompletedProcess(command, 0, f"{name}: {values[name]}\n")
            with patch.object(updater, "usb_id", return_value="18d1:4ee0"), patch.object(subprocess, "run", fake):
                with self.assertRaisesRegex(ValueError, "Unexpected"):
                    updater.flash(Path("3-3"), "fixture.img", "fastboot")

    def test_reject_modified_payload(self):
        with self.assertRaises(ValueError):
            updater.validate(b"ANDROID!" + bytes(8192), b"wrong", b"", bytes(8), bytes(32))


if __name__ == "__main__":
    unittest.main()
