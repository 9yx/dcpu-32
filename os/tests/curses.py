"""Exercise the Curses C ABI through the guest POSIX console."""
from io import BytesIO
from pathlib import Path
import select
import struct
import subprocess
import sys
import tarfile
import time


def wait_for(process, output, marker):
    deadline = time.monotonic() + 10
    while marker not in output:
        remaining = deadline - time.monotonic()
        assert remaining > 0 and select.select([process.stdout], [], [], remaining)[0], output
        data = process.stdout.read(4096)
        assert data, (output, process.stderr.read())
        output.extend(data)


def create_archive(path):
    directory = "usr/share/terminfo"
    names = b"test-primary|vt510-test|Curses test entry\0"
    # Use valid VT510 commands with distinguishable encodings.
    capabilities = {
        1: b"\x07",                         # bel
        2: b"\r",                           # cr
        3: b"\x1b[%i%p1%d;%p2%dr",            # csr
        5: b"\x1b[H\x1b[02J",                 # clear
        6: b"\x1b[K",                        # el
        10: b"\x1b[%i%p1%02d;%p2%dH$<1/>",     # cup
        13: b"\x1b[?025l",                  # civis
        16: b"\x1b[?025h\x1b[3 q",          # cnorm
        20: b"\x1b[?025h\x1b[1 q",          # cvvis
        25: b"\x1b(0",                       # smacs
        27: b"\x1b[01m",                     # bold
        34: b"\x1b[07m",                     # rev
        35: b"\x1b[01;07m",                  # smso
        36: b"\x1b[04m",                     # smul
        38: b"\x1b(B",                       # rmacs
        39: b"\x1b[00m",                     # sgr0
        45: b"\x1b[?5h$<2/>\x1b[?5l",         # flash
        52: b"\x1b[@",                       # ich1
        61: b"\x1bOZ!",                      # kcud1
        87: b"\x1bOZ",                       # kcuu1
        88: b"\x1b[?01l\x1b>",              # rmkx
        89: b"\x1b[?01h\x1b=",              # smkx
        101: b"\x1b[?1034l",                # rmm
        102: b"\x1b[?1034h",                # smm
        105: b"\x1b[%p1%dP",                 # dch
        110: b"\x1b[%p1%02dL",               # il
        115: b"%p2%s",                      # pfkey, shared with numeric hpa below
        117: b"[%p1%d:%p2%l%d:%p2%:-5.3s]", # pfx
        127: b"%p1%s",                      # malformed numeric vpa
        129: b"\x1bD",                       # ind
        130: b"\x1bM",                       # ri
        146: b"lAkBmCjDqHxV",                 # acsc, non-identity glyph map
        165: b"\r",                           # kent
        225: b"\x1b[34~",                    # kf20
        268: b"\x1b[85~",                    # kf63
        297: b"\x1b[39;49m",                 # op
        298: b"\x1b]104\x07",                # oc
        299: b"\x1b]4;%p1%d;rgb:%p2%d/%p3%d/%p4%d\x07",  # initc
        359: b"\x1b[3%p1%dm",                # setaf
        360: b"\x1b[4%p1%dm",                # setab
        361: b"%p2%Pa%p3%Pb%ga%s:%gb%s",    # pfxl with indirect string arguments
    }
    offsets = [-1] * (max(capabilities) + 1)
    strings = bytearray()
    for index, value in capabilities.items():
        offsets[index] = len(strings)
        strings.extend(value + b"\0")
    offsets[8] = offsets[115]               # hpa points to the same entry as pfkey
    numbers = [93, *([-1] * 12), 8, 64]
    flags = bytearray(30)
    flags[1] = 1                              # am
    flags[27] = 1                             # ccc
    header = struct.pack("<6h", 0o432, len(names), len(flags), len(numbers), len(offsets), len(strings))
    prefix = header + names + flags
    prefix += bytes(len(prefix) % 2)
    legacy = prefix + struct.pack(f"<{len(numbers) + len(offsets)}h", *numbers, *offsets) + strings
    label_names = b"v-label|Terminal with software-programmable labels\0"
    label_offsets = offsets.copy()
    label_strings = strings.copy()
    for index, value in {147: b"H%p1%d[%p2%s]", 156: b"SHOW-LABELS", 157: b"HIDE-LABELS"}.items():
        label_offsets[index] = len(label_strings)
        label_strings.extend(value + b"\0")
    label_numbers = numbers.copy()
    label_numbers[8:11] = [8, 1, 8]
    label_header = struct.pack("<6h", 0o432, len(label_names), len(flags), len(label_numbers), len(label_offsets), len(label_strings))
    hardware_labels = label_header + label_names + flags
    hardware_labels += bytes(len(hardware_labels) % 2)
    hardware_labels += struct.pack(f"<{len(label_numbers) + len(label_offsets)}h", *label_numbers, *label_offsets) + label_strings
    offsets[1] = offsets[129] = offsets[130] = -1
    region_only = prefix + struct.pack(f"<{len(numbers) + len(offsets)}h", *numbers, *offsets) + strings
    offsets[5] = len(strings)
    invalid = prefix + struct.pack(f"<{len(numbers) + len(offsets)}h", *numbers, *offsets) + strings
    names = b"term-wide|Wide number entry\0"
    wide_capabilities = {
        19: b"\x1b[A", 106: b"\x1b[%p1%dM", 110: b"\x1b[%p1%dL", 112: b"\x1b[%p1%dC",
        131: b"\x1b[0;%?%p6%t1%e22%;;%?%p2%t4%e24%;m$<2/>",  # sgr
        301: b"P(%p1%d)",  # scp, distinctive fixture for the callback
    }
    wide_strings = bytearray()
    wide_offsets = [-1] * (max(wide_capabilities) + 1)
    for index, value in wide_capabilities.items():
        wide_offsets[index] = len(wide_strings)
        wide_strings.extend(value + b"\0")
    wide = struct.pack("<6h", 0o1036, len(names), 0, 14, len(wide_offsets), len(wide_strings)) + names
    wide += bytes(len(wide) % 2)
    wide += struct.pack("<14i", 80, -1, 24, *([-1] * 10), 65536)
    wide += struct.pack(f"<{len(wide_offsets)}h", *wide_offsets) + wide_strings
    with tarfile.open(path, "w", format=tarfile.USTAR_FORMAT) as archive:
        for folder in ("usr", "usr/share", directory, f"{directory}/v", f"{directory}/74"):
            entry = tarfile.TarInfo(folder)
            entry.type, entry.mode = tarfile.DIRTYPE, 0o755
            archive.addfile(entry)
        for file, data in [("v/vt510-test", legacy), ("v/v-label", hardware_labels), ("v/v-region", region_only),
                           ("v/v-invalid", invalid), ("74/term-wide", wide)]:
            entry = tarfile.TarInfo(f"{directory}/{file}")
            entry.size, entry.mode = len(data), 0o644
            archive.addfile(entry, BytesIO(data))


emulator, *images = sys.argv[1:]
for image in images:
    archive = Path(image).with_suffix(".ustar")
    create_archive(archive)
    with subprocess.Popen(
        [emulator, "run", image, "200000000", "--ram-mib", "16", "--console", "--disk-ro", archive],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0,
    ) as process:
        try:
            output = bytearray()
            wait_for(process, output, b"MODE-SAVED")
            time.sleep(0.25)  # The restored mode must outlast the other snapshot's 100 ms timeout.
            process.stdin.write(b"m")
            wait_for(process, output, b"INPUT-RAW")
            process.stdin.write(b"\x03\x13\r")
            wait_for(process, output, b"INPUT-NL")
            process.stdin.write(b"\r\r")
            wait_for(process, output, b"INPUT-FLUSH")
            process.stdin.write(b"\x1bOZ?t")
            wait_for(process, output, b"INPUT-FRESH")
            process.stdin.write(b"f")
            wait_for(process, output, b"LINE-BYTES")
            process.stdin.write(b"abc\x18x\xc3\xa9\x08y\xc3\xa9\xe2\x82\xac\r")
            wait_for(process, output, b"LINE-WIDE")
            process.stdin.write(b"aa\x18Z\x08" + "Ж😀q\r".encode())
            wait_for(process, output, b"SCAN-LONG")
            # Pace the input so the emulator's 256-byte UART FIFO can drain.
            for _ in range(55):
                process.stdin.write(b" " * 40)
                time.sleep(0.03)
            process.stdin.write(b"99 1234\n")
            wait_for(process, output, b"META-SEVEN")
            process.stdin.write(b"\xc1")
            wait_for(process, output, b"META-EIGHT")
            process.stdin.write(b"\xc1")
            wait_for(process, output, b"READY")
            process.stdin.write(b"\x1b")
            time.sleep(0.2)  # notimeout() keeps the first key pending across this gap.
            process.stdin.write(b"OZ\x1b[34~\x1bOZ!\x1b[85~\x1b[A\x1b[99~\x1b")
            wait_for(process, output, b"OK")
            tail, errors = process.communicate(b"q", timeout=5)
            output.extend(tail)
            assert process.returncode == 0, (output, errors)
            assert b"\x1b[?1034lMETA-SEVEN" in output and b"\x1b[?1034hMETA-EIGHT" in output, output
            inherited = output.split(b"INHERIT-FRESH", 1)[1].split(b"INHERIT-END", 1)[0]
            fresh, stale = inherited.split(b"INHERIT-STALE", 1)
            assert fresh.count(b"\x1b[02J") == 1 and b"SAVED" in fresh and b"PEND!" in fresh, fresh
            assert stale.count(b"\x1b[02J") == 1 and b"SAVED" in stale, stale
            alerts = output.split(b"ALERT-NONE", 1)[1].split(b"ALERT-END", 1)[0]
            assert alerts == (b"ALERT-VISUAL" + 2 * b"\x1b[?5h\x1b[?5l"
                              + b"ALERT-AUDIBLE\x07\x07"
                              + b"ALERT-BOTH\x07\x1b[?5h\x1b[?5l"), alerts
            cursor = output.split(b"CURSOR-LOW-START", 1)[1].split(b"CURSOR-LOW-END", 1)[0]
            assert cursor == b"\x1b[19;34H\x1b[20;32H", cursor
            assert b"\x1b(0AHHB\x1b(B" in output, output
            assert b"\x1b[01;07mS" in output, output
            assert b"\x1b[31m\x1b[44mC" in output, output
            assert b"\x1b[32m\x1b[40mW" in output, output
            assert b"\x1b[36m\x1b[43mC" in output, output
            settings, suspended = output.split(b"PALETTE-ENDWIN", 1)
            suspended, resumed = suspended.split(b"PALETTE-RESUME", 1)
            definition = b"\x1b]4;6;rgb:1000/500/0\x07"
            assert settings.count(definition) == 1, output
            assert b"\x1b]104\x07" in suspended and definition not in suspended, output
            assert resumed.count(definition) == 1, output
            assert b"\x1b[05;18H" in output and b"$<1/>" not in output, output
            before_erase, erase = output.split(b"ERASE-BEGIN", 1)
            mode = before_erase.split(b"MODE-SAVED", 1)[1]
            restored, staged = mode.split(b"MODE-RESTORED", 1)
            assert restored.count(b"\x1b[02J") == 2, restored
            assert b"\x1b[02J" not in staged and staged.count(b"DCPU-32") == 1, staged
            assert b"\x1b[03;4H\x1b[00m\x1b[07mPress r" in output, output
            assert b"\x1b[03;10H\x1b[00m\x1b[07mq\x1b[00m" in output, output
            assert before_erase.count(b"\x1b[03;4H") == 1, output
            assert before_erase.count(b"\x1b[09;4H\x1b[00mTOP") == 1, output
            assert before_erase.count(b"\x1b[12;4HBOT") == 1, output
            assert before_erase.count(b"\x1b[10;4H\x1b[00mbbb\x1b[10;11H!") == 2, output
            assert b"\x1b[10;4H\x1b[00m   \x1b[10;11H \x1b[11;4Hbbb\x1b[11;11H!" in output, output
            assert before_erase.count(b"\x1b[00m\x1b[10;6H") == 2, output
            assert b"\x1b[15;3H\x1b[00m\x1b[01mW\x1b[00mIDE" in output, output
            assert b"\x1b[16;3H^A" in output, output
            assert b"\x1b[18;10H\x1b[00mx \x1b[19;9Hy  \x1b[20;8H    " in before_erase, output
            deferred, painted = erase.split(b"ERASE-UPDATE", 1)
            repainted, final = painted.split(b"ERASE-END", 1)
            final, physical = final.split(b"PHYSICAL-BEGIN", 1)
            assert b"ERASE-QUEUED" in deferred and b"\x1b[02J" not in deferred, output
            assert repainted.count(b"\x1b[02J") == 1 and b"DCPU-32" in repainted, output
            assert b"\x1b[18;8Hz" in repainted and b"ABx" not in repainted, output
            assert b"\x1b[02J" not in final, output
            assert b"\x1b[21;3H\x1b[00m\x1b[04m--------\x1b[22;3HA-------" in final, output
            forced, physical = physical.split(b"PHYSICAL-FLAG", 1)
            requested, physical = physical.split(b"PHYSICAL-ONCE", 1)
            once, rest = physical.split(b"PHYSICAL-END", 1)
            rest, cursor = rest.split(b"CURSOR-LEAVE", 1)
            assert forced.count(b"\x1b[02J") == 1 and b"NEXT" in forced and b"PREV" not in forced, output
            assert requested.count(b"\x1b[02J") == 1 and b"NEXT" in requested, output
            assert b"\x1b[02J" not in once + rest and b"NEXT" not in once, output
            left, cursor = cursor.split(b"CURSOR-MOVE", 1)
            moved, cursor = cursor.split(b"CURSOR-MODE", 1)
            modes, cursor = cursor.split(b"CURSOR-PARKED", 1)
            resumed, cursor = cursor.split(b"CURSOR-RESUMED", 1)
            normal, cursor = cursor.split(b"CURSOR-END", 1)
            assert left.count(b"\x1b[03;36H") == 1 and b"abc" in left, output
            assert moved == b"\x1b[03;36H", output
            hidden = b"\x1b[?025l"
            ordinary = b"\x1b[?025h\x1b[3 q"
            prominent = b"\x1b[?025h\x1b[1 q"
            assert modes.startswith(ordinary + hidden + prominent + hidden + ordinary), output
            assert modes.count(hidden) == 2 and resumed == hidden and normal == ordinary, output
            _, pad = cursor.split(b"PAD-BEGIN", 1)
            staged, pad = pad.split(b"PAD-UPDATE", 1)
            projected, pad = pad.split(b"PAD-ECHO", 1)
            echoed, pad = pad.split(b"PAD-SLIDE", 1)
            slided, after_pad = pad.split(b"PAD-END", 1)
            assert staged == b"", output
            assert b"\x1b[13;21H\x1b[00mIJK\x1b[14;21HVWX" in projected, output
            assert b"\x1b[13;22H\x1b[00m!" in echoed and b"\x1b[13;23H\x1b[00m\x1b[01m?" in echoed, output
            assert b"\x1b[19;1H\x1b[00mCLIP" in slided, output
            _, subpad = after_pad.split(b"SUBPAD-START", 1)
            subpad, _ = subpad.split(b"SUBPAD-END", 1)
            assert b"\x1b[07;31H\x1b[00m\x1b[01mVQ.\x1b[08;31H..." in subpad, output
            assert b"\x1b[?01h\x1b=" in output and b"\x1b[?01l\x1b>" in output, output
            assert output.endswith(b"curses ok\nconsole: stopped\n"), output
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()
print("Guest Curses loaded terminfo over 9P and handled windows, VT510 keypad, Escape and termios")
