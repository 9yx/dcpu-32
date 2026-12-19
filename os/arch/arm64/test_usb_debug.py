import ctypes
import hmac
import struct
import subprocess
import tempfile
from pathlib import Path
import tablet_update as updater
import unittest
from unittest.mock import patch

import usb_debug as client
import apps


class HostTest(unittest.TestCase):
    def test_bootonce_requires_quiet_window_and_never_retries(self):
        import check_apps
        route = ("B=00000001 D=00000000\nS=00000001 I=000003C0\n"
                 "C=00000440 P=000000F0\nG=00000000 V=00000001")
        after = route.replace("B=00000001 D=00000000", "B=00000000 D=00000010")
        local = ("P=00000013 E=00000000\nN=00000000 A=00000000\n"
                 "C=00000000 G=00000000\nR=00000000 T=00000005")
        result = ("R=00000000 B=00000000\nC=00000012 I=00000013\n"
                  "D=00004B00 E=00080000\nT=00000000 A=00000010")
        cores = " ".join(f"{i}={int(i != 0):08X}" for i in range(8))
        for window, reply, final, attempts in [
            ("refused", result, after, 0), (route, "timeout", after, 1),
            (route, result, route, 1), (route, result, after, 1),
        ]:
            responses = [route, window, local, reply, final, local, cores]
            with patch.object(check_apps, "run_line", side_effect=responses) as run, \
                 patch.object(check_apps, "status", side_effect=[(0, 0, 1, 2), (0, 0, 1, 3)]), \
                 patch("builtins.print"):
                if window == route and reply == result and final == after:
                    check_apps.check_core_probe(10, "bootonce")
                else:
                    with self.assertRaises(AssertionError):
                        check_apps.check_core_probe(10, "bootonce")
                self.assertEqual(sum(call.args[1] == "bootonce" for call in run.call_args_list), attempts)

    def test_application_package_and_activation(self):
        image = bytes(0x2001)
        key = bytes(32)
        data = apps.package(image, key, 42, "grep")
        self.assertEqual(len(data) % apps.BLOCK, 0)
        self.assertEqual(data[-40:-32], (42).to_bytes(8, "little"))
        self.assertEqual(data[-32:], hmac.digest(key, b"DC32-ARM64-ELF-v1" + data[:-32], "sha256"))
        with patch.object(apps, "transfer", return_value=apps.BLOCK) as send, \
             patch.object(apps, "run_line", side_effect=["OK", "42", "install error 22"]):
            apps.upload(10, data)
            self.assertEqual(send.call_count, len(data) // apps.BLOCK)
            with self.assertRaises(RuntimeError):
                apps.upload(10, data)
            with self.assertRaises(ValueError):
                apps.upload(10, data[:-1])

    def test_screenshot_png(self):
        from PIL import Image

        def fake(fd, code, size, page=0, **kwargs):
            if code == 0x5a:
                return struct.pack("<4sHHHHI", b"DCS1", 1200, 2000, 3, 0, 10000)
            self.assertEqual((code, size), (0x5b, 60))
            return struct.pack("<HH", 3, page) + bytes([0x33, 0x22, 0x11, 240]) * 14

        with tempfile.TemporaryDirectory() as work, patch.object(client, "receive", fake), patch("builtins.print"):
            path = Path(work) / "screen.png"
            client.screenshot(10, path)
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)
            with Image.open(path) as frame:
                self.assertEqual(frame.size, (1200, 2000))
                self.assertEqual(frame.getpixel((1199, 1999)), (17, 34, 51))
            with self.assertRaises(FileExistsError):
                client.screenshot(10, path)

    def test_reject_stale_short_and_invalid_screenshots(self):
        for generation, page, count, reason in [(2, 0, 1, "changed"), (1, 1, 1, "changed"),
                                                 (1, 0, 0, "Invalid"), (1, 0, 1, "Incomplete")]:
            header = struct.pack("<4sHHHHI", b"DCS1", 1200, 2000, 1, 0, 1)
            packet = struct.pack("<HH4B", generation, page, 1, 2, 3, count) + bytes(52)
            with patch.object(client, "receive", side_effect=[header, packet]):
                with self.assertRaisesRegex(ValueError, reason):
                    client.screen_rgb(10)

    def test_submit_one_line_and_read_only_new_output(self):
        with patch.object(client, "status", return_value=(0, 1, bytes(8), 0)), \
             patch.object(client, "receive", return_value=(513).to_bytes(4, "little")), \
             patch.object(client, "send") as send, patch.object(client, "drain") as drain, \
             patch("builtins.print") as output:
            for bad in ("", "a" * 97, "a\np", "€" * 33, "\x1b"):
                with self.assertRaises(ValueError):
                    client.run_line(10, bad)
            send.assert_not_called()
            drain.side_effect = lambda fd, cursor, buf: buf.extend(
                b"\r> echo 123456789012345\n123456789012345\n\r> uname ")
            client.run_line(10, "echo 123456789012345")
            output.assert_called_once_with("123456789012345", flush=True)
            self.assertEqual([x.args for x in send.call_args_list],
                             [(10, 0x58, ch, i) for i, ch in enumerate(b"echo 123456789012345\n")])
            self.assertEqual(drain.call_args.args[:2], (10, 513))
            with self.assertRaisesRegex(ValueError, "interleaved"):
                client.run_line(10, "uname")

            send.reset_mock()
            drain.side_effect = lambda fd, cursor, buf: buf.extend(
                "\r> echo Ёж\nЁж\n\r> uname ".encode())
            client.run_line(10, "echo Ёж")
            output.assert_called_with("Ёж", flush=True)
            self.assertEqual([x.args for x in send.call_args_list],
                             [(10, 0x58, ch, i) for i, ch in enumerate("echo Ёж\n".encode())])

    def test_button_prompt_before_usb_echo_does_not_repeat_command(self):
        with patch.object(client, "status", return_value=(0, 1, bytes(8), 0)), \
             patch.object(client, "receive", return_value=bytes(4)), \
             patch.object(client, "send") as send, patch.object(client, "drain") as drain, \
             patch("builtins.print"):
            reply = b"\r> rm a  \nOK\n\r> files \r> uname "
            drain.side_effect = lambda fd, cursor, buf: buf.extend(b"\r> files " * 2 + reply)
            self.assertEqual(client.run_line(10, "rm a"), "OK")
            self.assertEqual(send.call_count, len(b"rm a\n"))
            for bad in (b"\r> files \n" + reply, b"\r> other " + reply,
                        reply + b"\r> file", reply + b"\r> echo x\nbad\n\r> files "):
                drain.side_effect = lambda fd, cursor, buf: buf.extend(bad)
                with self.assertRaisesRegex(ValueError, "interleaved"):
                    client.run_line(10, "rm a")

    def test_reset_report_is_not_console_text(self):
        def report(fd, request):
            ctypes.memmove(request.data, b"DCHF\x05\x02\x01\0", 8)
            return 8

        with patch.object(client, "transfer", report), self.assertRaisesRegex(
                RuntimeError, "CPU 5 handoff stopped at stage 2, affinity 1"):
            client.drain(10, 0, bytearray())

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

    def test_bootstrap_and_restore_only_boot_b(self):
        port = Path("3-3")
        writes = []
        userspace = False

        def fake(command, **kwargs):
            nonlocal userspace
            self.assertEqual(command[:3], [updater.sys.executable, "-s", "usb:3-3"])
            op, *args = command[3:]
            response = ""
            if op == "getvar":
                name, = args
                values = {"product": "TB128FU" if userspace else "P89990GA1",
                          "is-userspace": "yes" if userspace else "no",
                          "current-slot": "b", "unlocked": "yes", "slot-successful:a": "yes",
                          "slot-unbootable:a": "no", "slot-unbootable:b": "no",
                          "slot-retry-count:b": "7", "snapshot-update-status": "none",
                          "partition-size:boot_b": "0x6000000"}
                response = f"{name}: {values[name]}\n"
            elif op == "flash":
                self.assertTrue(userspace)
                self.assertEqual(args[0], "boot_b")
                writes.append(Path(args[1]).read_bytes())
            elif op == "reboot":
                self.assertIn(args, ([], ["fastboot"], ["bootloader"]))
                userspace = args == ["fastboot"]
            else:
                self.assertEqual([op, *args], ["--set-active=b"])
            return subprocess.CompletedProcess(command, 0, response)

        with tempfile.TemporaryDirectory() as work, patch.object(updater, "OUT", Path(work)), \
             patch.dict(updater.os.environ, FASTBOOT=updater.sys.executable), \
             patch.object(updater, "one_port", return_value=port), patch.object(updater, "wait"), \
             patch.object(updater, "usb_id", side_effect=lambda _: "18d1:4ee0" if userspace else "18d1:d00d"), \
             patch.object(updater, "connect"), patch.object(updater, "describe"), \
             patch.object(subprocess, "run", fake):
            for build in (b"newbuild", b"oldbuild"):
                with patch.object(updater, "payload", return_value=(build, build)), \
                     patch.object(updater, "status", return_value=(0, 0, build, 0)):
                    updater.update(bootstrap=True)
        self.assertEqual(writes, [b"newbuild", b"oldbuild"])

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
