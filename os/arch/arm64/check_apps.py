"""Exercise guest utilities through a paired tablet with an empty /tmp."""
import argparse
import base64
import re
from pathlib import Path
from shlex import quote
from time import monotonic
from apps import COMMANDS, upload

from usb_debug import OUT, connect, run_line, status


def replace(fd, name, unchanged):
    image = (OUT / "bin" / name).read_bytes()
    before = status(fd)
    start = run_line(fd, "uptime")
    old = run_line(fd, "app-id " + name)
    other = run_line(fd, "app-id " + unchanged)
    assert int(old) > 0 and int(other) > 0
    assert int.from_bytes(image[-40:-32], "little") > int(old), f"Rebuild {name} first"
    damaged = bytearray(image)
    damaged[4096] ^= 1
    try:
        upload(fd, bytes(damaged))
    except RuntimeError as error:
        if str(error) != "Executable was not installed":
            raise
    else:
        raise AssertionError("Corrupt executable accepted")
    assert run_line(fd, "app-id " + name) == old
    upload(fd, image)
    assert run_line(fd, "app-id " + unchanged) == other
    assert run_line(fd, "uptime") >= start
    after = status(fd)
    assert after[2] == before[2] and after[3] > before[3]


def write_lines(run, name, script):
    # The monitor accepts at most 96 bytes per command.
    for line in script.splitlines():
        while True:
            piece, line = line[:42], line[42:]
            fmt = "%s" if line else r"%s\n"
            run(f"sh -c printf '{fmt}' {quote(piece)} >>/tmp/{name}", "")
            run("status", "0")
            if not line:
                break


def check_std(run):
    run("ls", "(empty)")
    for command in ("stdprobe check", "sh -c stdprobe check", "pmexec stdprobe check"):
        run(command, "std main fs env time process threads ok")
        run("status", "0")
        run("ls", "(empty)")


def check_bpfprof(run):
    # The command and its profile share the console. Use a private test file
    # with a trailing newline to keep the child's output on separate lines.
    path = "/tmp/profile-input"
    run("sh -c echo sample > " + path, "")
    try:
        for copies in (1, 2, 1):
            report = run("bpfprof -- cat" + (" " + path) * copies)
            run("status", "0")
            assert report.startswith("sample\n" * copies), report
            assert re.search(r"elapsed_us \d+ +user_us \d+ +system_us \d+", report), report
            assert re.search(r"bpfprof: PID [1-9]\d*, guest POSIX requests", report), report
            counts = {name: int(n) for n, name in re.findall(
                r"^(\d+) (\w+) \(\d+\)$", report, re.MULTILINE)}
            assert counts["EXEC_BEGIN"] == counts["STARTUP_IDS_MATCH"] == 1, counts
            assert counts["READ"] == 2 * copies, counts
            assert counts["WRITE"] == counts["CLOSE"] == copies, counts
    finally:
        run("rm -f " + path, "")
    for command, code in (("false", "1"), ("missing-profile-command", "127"),
                          ("--cpu true", "2"), ("-p 1", "2")):
        report = run("bpfprof " + command)
        run("status", code)
        if code == "2":
            assert "CPU sampling unavailable" in report, report


def check_pmshell(run):
    run("pmshell list", "")
    run("pmshell run echo foreground", "foreground")
    run("pmshell run false", "")
    run("status", "1")
    for target, code in (("1", "1"), ("0", "2"), ("-1", "2"), ("2147483648", "2")):
        run("pmshell close " + target)
        run("status", code)
    pid = run("pmshell start sleep 15")
    assert pid.isdecimal() and int(pid) > 2, pid
    try:
        for action, stopped in (("stop", True), ("resume", False), ("stop", True)):
            run(f"pmshell {action} {pid}", "")
            run("status", "0")
            job = run("pmshell list").split()
            assert len(job) == 3 and job[0] == pid and job[2] == "sleep", job
            assert (job[1] == "T") == stopped, job
    finally:
        run("pmshell close " + pid, "")
    run("status", "0")
    run("sleep .2", "")
    run("pmshell list", "")
    # An unrelated shell can leave an orphan to exit on its own.
    orphan = run("sh -c sleep .2 & echo $!")
    assert orphan.isdecimal(), orphan
    run("sleep .5", "")
    assert "<defunct>" not in run("ps -el")
    run("proctest slots", "")
    run("status", "0")


def check_pmcpl(run):
    run("sh -c pmcpl list | wc -l", "3")
    run("status", "0")
    original = dict(line.split("=") for line in run("pmcpl list").splitlines())
    assert set(original) == {"swap", "double-click", "blink"}
    for key, candidate, invalid in (("swap", 1, 2), ("double-click", 379, 0), ("blink", 0, 10001)):
        old = int(original[key])
        value = candidate if old != candidate else (0 if key == "swap" else 500)
        try:
            run(f"pmcpl set {key} {value}", "")
            run("status", "0")
            run(f"pmcpl set {key} {invalid}", f"pmcpl: {key}: invalid value")
            run("status", "2")
            run(f"pmcpl get {key}", f"{key}={value}")
        finally:
            run(f"pmcpl set {key} {old}", "")
            run("status", "0")
    assert dict(line.split("=") for line in run("pmcpl").splitlines()) == original
    run("pmcpl bell", "pmcpl: bell: speaker unavailable")
    run("status", "1")


def check_pmfile(run):
    def action(args, expected="", status="0"):
        run("pmfile /tmp/f " + args, expected)
        run("status", status)

    run("pmfile /data/bin open echo launched", "launched")
    run("status", "0")
    run("pmfile /tmp mkdir f", "")
    run("status", "0")
    try:
        action("mkdir src")
        run("sh -c echo original >/tmp/f/src/a", "")
        action("open src", "a")
        run("pmfile /tmp/f/src up", "src/")
        action("copy src dst --confirm")
        action("list", "dst/\nsrc/")
        run("cmp /tmp/f/src/a /tmp/f/dst/a", "")
        run("status", "0")
        action("move dst moved --confirm")
        action("list", "moved/\nsrc/")
        action("delete moved --confirm", None, "1")
        run("sh -c echo keep >/tmp/f/b", "")
        run("sh -c echo data >/tmp/f/a", "")
        for unconfirmed in ("copy a b", "move a b", "delete a"):
            action(unconfirmed, None, "2")
        run("cat /tmp/f/b", "keep")
        run("cat /tmp/f/a", "data")
        run("ln -s b /tmp/f/link", "")
        run("status", "0")
        action("copy a link --confirm", None, "1")
        action("delete link --confirm")
        run("cat /tmp/f/b", "keep")
        action("delete ../f/b --confirm", None, "1")
        action("copy a b --confirm")
        run("cat /tmp/f/b", "data")
        action("delete a --confirm")
        action("list", "b\nmoved/\nsrc/")
    finally:
        run("rm -rf /tmp/f", "")
        run("status", "0")


def check_spooler(run):
    fixtures = Path(__file__).resolve().parents[2] / "gpi/tests/fixtures"

    def decode(name, target):
        data = base64.b64encode((fixtures / name).read_bytes()).decode()
        run("sh -c echo begin-base64 600 file >/tmp/encoded", "")
        for i in range(0, len(data), 64):
            run(f"sh -c echo {data[i:i+64]} >>/tmp/encoded", "")
        run("sh -c echo ==== >>/tmp/encoded", "")
        run(f"uudecode -o /tmp/{target} /tmp/encoded", "")
        run("status", "0")
        run("rm /tmp/encoded", "")

    run("pmexec -c printf '<%s>' 'a b' ''", "<a b><>")
    run("status", "0")
    run("pmexec false", "")
    run("status", "1")
    run("pmexec no-such", "")
    run("status", "127")
    assert "usage" in run("pmexec -c echo 'bad")
    run("status", "2")
    run("pmspool /tmp list", "pmspool: list: 13")
    run("status", "1")
    run("pmspool /tmp/q list", "")
    run("status", "0")
    try:
        decode("ibm4201-std-line.met", "source")
        decode("ibm4201-line-newframe-enddoc.bin", "expected")
        run("pmspool /tmp/q submit /tmp/expected", "pmspool: submit: 22")
        run("status", "1")
        run("pmspool /tmp/q list", "")
        run("pmspool /tmp/q submit /tmp/source", "")
        run("status", "0")
        state, job = run("pmspool /tmp/q list").split()
        assert state == "Queued" and job.endswith(".met")
        run(f"pmspool /tmp/q cancel {job}", "")
        run("status", "0")
        run("pmspool /tmp/q list", "")
        run("cp /tmp/source /tmp/q/.failed-test", "")
        run("pmspool /tmp/q retry .failed-test", "")
        run("status", "0")
        state, job = run("pmspool /tmp/q list").split()
        assert state == "Queued" and job.endswith(".met")
        run("pmspool /tmp/q print", "")
        run("status", "0")
        output = "/tmp/q/" + job[:-4] + ".prn"
        run(f"cmp /tmp/expected {output}", "")
        run("status", "0")
        run(f"rm {output}", "")
        run("cp /tmp/source /tmp/q/page.met", "")
        run("gpi-spooler --once /tmp/q", "")
        run("status", "0")
        run("cmp /tmp/expected /tmp/q/page.prn", "")
        run("status", "0")
        run("ls /tmp/q", "page.prn")
        # A distinct sentinel makes accidental replacement observable.
        run("cp /tmp/source /tmp/q/page.prn", "")
        for source in ("source", "expected"):
            run(f"cp /tmp/{source} /tmp/q/page.met", "")
            assert "File retained" in run("gpi-spooler --desktop-once /tmp/q")
            run("status", "1")
            run(f"sh -c cmp /tmp/{source} /tmp/q/.failed-*", "")
            run("status", "0")
            run("sh -c rm /tmp/q/.failed-*", "")
            if source == "source":
                run("cmp /tmp/source /tmp/q/page.prn", "")
                run("status", "0")
                run("rm /tmp/q/page.prn", "")
            run("ls /tmp/q", "")
    finally:
        run("sh -c rm -f /tmp/q/*.met /tmp/q/*.prn /tmp/q/.failed-* /tmp/q/.printing-*")
        run("rm -f /tmp/source /tmp/expected /tmp/encoded")
        run("rmdir /tmp/q", "")
        run("status", "0")


def check_generators(run):
    fixtures = Path(__file__).resolve().parents[2] / "tests/generators"
    # The host test compiles and executes the sources with these checksums.
    expected = {}
    for line in (fixtures / "cksum.txt").read_text().splitlines():
        crc, size, name = line.split()
        expected[name] = f"{crc} {size}"

    def generate(spec, command, names):
        try:
            write_lines(run, "spec", (fixtures / spec).read_text())
            run(f"sh -c cd /tmp && {command}", "")
            run("status", "0")
            for name in names:
                path = "/tmp/" + name
                run("cksum " + path, expected[name] + " " + path)
        finally:
            run("rm -f /tmp/spec " + " ".join("/tmp/" + name for name in names))

    run("ls", "(empty)")
    generate("standalone.l", "lex -t /tmp/spec > standalone.c", ["standalone.c"])
    generate("scanner.l", "lex -n /tmp/spec", ["lex.yy.c"])
    generate("grammar.y", "yacc -d -l /tmp/spec", ["y.tab.c", "y.tab.h"])
    generate("word.y", "yacc -dltv -b calc -p calc /tmp/spec",
             ["calc.tab.c", "calc.tab.h", "calc.output"])
    generate("word.y", "yacc -l /tmp/spec && mv y.tab.c portable.c", ["portable.c"])
    run("yacc /tmp/missing", "yacc: cannot read specification")
    run("status", "1")
    run("ls", "(empty)")


def check_awk(run):
    # Reuse the DCPU-32 shell script. USB lines are limited to 96 bytes.
    script = (Path(__file__).resolve().parents[2] / "tests/awk.sh").read_text()
    for path in ("data", "utf8", "sum.awk"):
        script = script.replace("/" + path, "/tmp/" + path)
    try:
        run(r"sh -c printf 'alpha:5\nbeta:7\nalpha:11\n' >/tmp/data", "")
        run("put /tmp/utf8 xЖz", "OK")
        run('put /tmp/sum.awk $1 ~ pattern { total[$1] += $2 } END { print total["alpha"] }', "OK")
        write_lines(run, "checks", script)
        run("sh /tmp/checks", "math 4.47\n126\n16\n3\nhello\npipe\n3 Ж\nawk-ok")
        run("status", "0")
        run("sh -c echo 10 5 | awk '{print $1 + $2}'", "15")
        run("sh -c echo 1 2 3 | awk '{for(i=1;i<=NF;i++) t+=$i} END{print t}'", "6")
        run("sh -c awk 'BEGIN{print 1/0}'", "awk: division by zero")
        run("status", "2")
        run("awk -F: -v pattern=^a -f /tmp/sum.awk < /tmp/data", "16")
        run("status", "0")
    finally:
        run("rm -f /tmp/data /tmp/utf8 /tmp/sum.awk /tmp/message /tmp/checks")
    run("ls", "(empty)")


def check_m4(run):
    # Same input as the two DCPU-32 boot profiles, with tablet namespace paths.
    macros = (Path(__file__).resolve().parents[2] / "tests/m4.in").read_text()
    try:
        run("sh -c echo included >/tmp/part", "")
        run("sh -c echo VALUE >/tmp/value", "")
        for line in macros.replace("/part", "/tmp/part").splitlines():
            run(f"sh -c echo {quote(line)} >>/tmp/macros", "")
            run("status", "0")
        run("m4 /tmp/macros",
            "[alpha:beta]\ntemporary\n[1:2]\n35\nincluded\nfirst\ndeferred\nchild\n0")
        run("status", "0")
        run("m4 -DVALUE=one /tmp/value -UVALUE /tmp/value -D VALUE=two /tmp/value",
            "one\nVALUE\ntwo")
        run("m4 -s /tmp/value", '#line 1 "/tmp/value"\nVALUE')
        run("m4 -- /tmp/value", "VALUE")
        run("m4 - < /tmp/value", "VALUE")
        run("sh -c echo 'm4exit(7)' | m4", "")
        run("status", "7")
    finally:
        run("rm -f /tmp/macros /tmp/value /tmp/part")
    run("ls", "(empty)")


def check_accounts(run):
    # Never provision or clean up an existing account directory.
    run("mkdir -m 700 /data/etc", "")
    run("status", "0")
    try:
        for name, line in (("passwd", "tester:x:0:0:Test:/tmp:/bin/sh"),
                           ("group", "demo:x:42:tester"),
                           ("console-login", "tester")):
            run(f"sh -c umask 077; echo {line} >/data/etc/{name}", "")
            run("status", "0")
        run("logname", "tester")
        message = run("sh -c echo greeting | write tester")
        assert message.startswith("Message from tester (tty)") and message.endswith("greeting\nEOT")
        run("status", "0")
        run("sh -c echo id -g | newgrp demo", "42")
        run("sh -c echo id -gn | newgrp demo", "demo")
        run("id -g", "0")
        run("chmod 622 /data/etc/group", "")
        run("status", "0")
        run("sh -c echo id -g | newgrp demo", "newgrp: demo: cannot change group\n0")
    finally:
        run("rm -f /data/etc/group /data/etc/passwd /data/etc/console-login")
        run("rmdir /data/etc", "")
        run("status", "0")


def check_core_probe(fd, command):
    before = status(fd)
    busy = command == "bootbusy"
    borrow = command == "bootborrow"
    snapshot = {"timertest": "irqinfo", "boottimer": "bootirq",
                "bootbusy": "bootirq", "bootppi": "bootirq", "bootborrow": "bootirq"}.get(command)
    if snapshot:
        initial = run_line(fd, snapshot).strip()
        affinity = int(snapshot == "irqinfo")
        control = "5" if busy or borrow or command == "bootppi" else "[02]"
        if not re.fullmatch(
                rf"P=00000013 F=0124F800\nD=[0-9A-F]{{8}} A={affinity:08X}"
                r"\nW=[0-9A-F]{8} E=[0-9A-F]{8}" rf"\nT=0000000{control} G=0000000[1-9A-F]", initial):
            raise AssertionError((snapshot, initial))
    if borrow:
        local = run_line(fd, "bootppi").strip()
        if (initial.split()[2:6] != ["D=00000000", "A=00000000", "W=00000000", "E=00000000"]
                or local != ("P=00000013 E=00000000\nN=00000000 A=00000000\n"
                             "C=00000000 G=00000000\nR=00000000 T=00000005")):
            raise AssertionError((command, initial, local))
    if command in ("bootwindow", "bootonce"):
        route = run_line(fd, "bootroute").strip()
    if command == "bootonce":
        if (not route.startswith("B=00000001 D=00000000\n")
                or run_line(fd, "bootwindow").strip() != route):
            raise AssertionError(("bootwindow", route))
        local = run_line(fd, "bootppi").strip()
        if local != ("P=00000013 E=00000000\nN=00000000 A=00000000\n"
                     "C=00000000 G=00000000\nR=00000000 T=00000005"):
            raise AssertionError(("bootppi", local))
    reply = run_line(fd, "boottimer" if busy else command).strip()
    if command == "bootonce":
        match = re.fullmatch(
            r"R=00000000 B=00000000\nC=00000012 I=00000013"
            r"\nD=([0-9A-F]{8}) E=00080000\nT=00000000 A=00000010", reply)
        actual = run_line(fd, "bootroute").strip()
        ppi = run_line(fd, "bootppi").strip()
        expected = route.replace("B=00000001 D=00000000", "B=00000000 D=00000010", 1)
        if (not match or not 19_200 <= int(match[1], 16) < 960_000
                or actual != expected or ppi not in (local, local.replace("N=00000000", "N=00080000"))):
            raise AssertionError((command, reply, actual, ppi))
    elif command in ("bootroute", "bootwindow"):
        match = re.fullmatch(
            r"B=0000000([13]) D=00000000\nS=0000000([0-7]) I=([0-9A-F]{8})"
            r"\nC=([0-9A-F]{8}) P=([0-9A-F]{8})\nG=([0-9A-F]{8}) V=00000001", reply)
        if not match or run_line(fd, command).strip() != reply:
            raise AssertionError((command, reply))
        if command == "bootwindow" and (reply != route or run_line(fd, "bootroute").strip() != route):
            raise AssertionError((command, route, reply))
        blocked, sre, daif, ctl, pmr, group = (int(word, 16) for word in match.groups())
        if not daif & 0x80 or daif & ~0x3c0:
            raise AssertionError((command, reply))
        if sre & 1:
            if blocked != 1 or ctl == 0xffffffff or pmr > 255 or group > 1:
                raise AssertionError((command, reply))
        elif blocked != 3 or (ctl, pmr, group) != (0xffffffff,) * 3:
            raise AssertionError((command, reply))
    elif command == "bootppi":
        match = re.fullmatch(
            r"P=00000013 E=00000000\nN=([0-9A-F]{8}) A=00000000"
            r"\nC=([0-9A-F]{8}) G=[0-9A-F]{8}\nR=000000[0-9A-F]{2} T=00000005", reply)
        if (not match or int(match[2], 16) & (2 << (2 * (19 - 16)))
                or initial.split()[2:6] != ["D=00000000", "A=00000000", "W=00000000", "E=00000000"]
                or run_line(fd, command).strip() != reply or run_line(fd, snapshot).strip() != initial):
            raise AssertionError((command, initial, reply))
        print("PPI 19 pending", bool(int(match[1], 16) & (1 << 19)))
    elif busy:
        # Boot firmware left CNTV enabled and expired. Require refusal,
        # no programmed interval, no live SPIs and unchanged GIC state.
        if (initial.split()[2:6] != ["D=00000000", "A=00000000", "W=00000000", "E=00000000"]
                or reply != ("R=00000002 N=00000000\nD=00000000 T=00000000\n"
                             "P=0000003B Y=007904F4\nE=00000000 A=00000000")
                or run_line(fd, snapshot).strip() != initial):
            raise AssertionError((command, initial, reply))
    elif snapshot:
        match = re.fullmatch(
            r"R=00000000 N=([0-9A-F]{8})\nD=([0-9A-F]{8}) T=00000007"
            r"\nP=([0-9A-F]{8}) Y=([0-9A-F]{8})\nE=([0-9A-F]{8}) A=([0-9A-F]{8})", reply)
        if not match or run_line(fd, snapshot).strip() != initial:
            raise AssertionError((command, initial, reply))
        ticks, elapsed, pidr, typer, enabled, active = (int(word, 16) for word in match.groups())
        if borrow and ((pidr, typer, enabled, active) != (0x3b, 0x7904f4, 0, 0)
                       or run_line(fd, "bootppi").strip() != local):
            raise AssertionError((command, local, reply))
        if not (ticks == 19200
                and ticks <= elapsed < 20 * ticks and (pidr >> 4) & 15 in (3, 4)
                and max(enabled, active) <= (typer & 31) * 32):
            raise AssertionError((command, initial, reply))
    elif command == "slotrun":
        match = re.fullmatch(
            r"M=([0-9A-F]{8}) N=([0-9A-F]{8})\nX=([0-9A-F]{8}) S=([0-9A-F]{8})"
            r"\nRC=00000000 D=([0-9A-F]{8})", reply)
        if not match or run_line(fd, "status").strip() != "0":
            raise AssertionError((command, reply))
        mask, rounds, different, siblings, dispatched = (int(word, 16) for word in match.groups())
        if not (mask & 3 == 0 and mask.bit_count() == 9 and 2 <= rounds <= 64
                and 0 < different <= rounds and 0 < siblings <= rounds and 2 * rounds < dispatched <= 7 * rounds):
            raise AssertionError((command, reply))
        stats = run_line(fd, "slotstat").strip()
        match = re.fullmatch(r"WIDTH=([0-9A-F]{8}) PEAK=([0-9A-F]{8})", stats)
        if not match or run_line(fd, "status").strip() != "0":
            raise AssertionError((command, stats))
        width, peak = (int(word, 16) for word in match.groups())
        if not (2 <= peak <= width <= 7 and 2 * (rounds - 1) + width <= dispatched <= width * rounds):
            raise AssertionError((command, reply, stats))
    elif command == "forkrun":
        match = re.fullmatch(
            r"fork exec waitpid OK\nP=([0-9A-F]{8}) C=([0-9A-F]{8})"
            r"\nDT=([0-9A-F]{8}) T=([0-9A-F]{8})\nRC=00000000 D=00000003", reply)
        if not match or run_line(fd, "status").strip() != "0":
            raise AssertionError((command, reply))
        parent, child, overlap, tp = (int(word, 16) for word in match.groups())
        if not (all(0x42001004 <= pc <= 0x42200000 and pc % 4 == 0 for pc in (parent, child))
                and overlap > 0 and 0x40804000 <= tp < 0x40904000 and tp % 4096 == 0):
            raise AssertionError((command, reply))
    elif command == "pairtest":
        match = re.fullmatch(
            r"fork exec waitpid OK\nPARENT=([0-9A-F]{8})\nCHILD=([0-9A-F]{8})\nRC=00000000", reply)
        if not match or run_line(fd, "status").strip() != "0":
            raise AssertionError((command, reply))
        parent, child = (int(word, 16) for word in match.groups())
        if min(parent, child) < 2 or parent == child:
            raise AssertionError((command, reply))
    elif command == "migrtest":
        match = re.fullmatch(
            r"fork exec waitpid OK\nM=000000FE N=00000007\nPC=([0-9A-F]{8}) E=56000000"
            r"\nTP=([0-9A-F]{8}) R=00000000", reply)
        if not match or run_line(fd, "status").strip() != "0":
            raise AssertionError((command, reply))
        pc, tp = (int(word, 16) for word in match.groups())
        if not (0x42001004 <= pc <= 0x42200000 and pc % 4 == 0
                and 0x40804000 <= tp < 0x40904000 and tp % 4096 == 0):
            raise AssertionError((command, reply))
    elif command == "apptest":
        match = re.fullmatch(
            r"fork exec waitpid OK\nCPU=([0-9A-F]{8})\nPC=([0-9A-F]{8})\nESR=56000000"
            r"\nSP=([0-9A-F]{8})\nTP=([0-9A-F]{8})\nRC=00000000", reply)
        if not match or run_line(fd, "status").strip() != "0":
            raise AssertionError((command, reply))
        cpu, pc, sp, tp = (int(word, 16) for word in match.groups())
        if not (4 <= cpu <= 7 and 0x42001004 <= pc <= 0x42200000 and pc % 4 == 0
                and sp != 0 and sp % 16 == 0 and 0x40804000 <= tp < 0x40904000 and tp % 4096 == 0):
            raise AssertionError((command, reply))
    elif command == "childtest":
        match = re.fullmatch(r"fork exec waitpid OK\nMASK=000000FE\nSLOT=([0-9A-F]{8})\nRC=00000000", reply)
        if not match or int(match[1], 16) < 2 or run_line(fd, "status").strip() != "0":
            raise AssertionError((command, reply))
    elif reply.split() != [f"{i}={0xfe if i == 0 else 0:08X}" for i in range(8)]:
        raise AssertionError((command, reply))
    states = run_line(fd, "cores").split()
    if states != [f"{i}={int(i != 0):08X}" for i in range(8)]:
        raise AssertionError(("cores", states))
    after = status(fd)
    if before[2] != after[2] or before[3] >= after[3]:
        raise AssertionError((before, after))
    print(command, *reply.split(), "secondaries offline")
    if command == "apptest":
        return cpu


def check_handoff(fd):
    """Run two rotations on the boot cluster, starting at the current CPU."""
    before = status(fd)
    seen = []
    for _ in range(6):
        reply = run_line(fd, "cpuprobe").strip()
        match = re.fullmatch(r"fork exec waitpid OK\nCPU=([0-9A-F]{8})\nPC=([0-9A-F]{8})\nESR=56000000", reply)
        assert match, reply
        cpu, pc = (int(word, 16) for word in match.groups())
        assert 1 <= cpu <= 3 and 0x42001004 <= pc <= 0x42200000 and pc % 4 == 0
        assert not seen or cpu == seen[-1] % 3 + 1
        seen.append(cpu)
        assert run_line(fd, "status").strip() == "0"
        states = run_line(fd, "cores").split()
        assert states == [f"{i}={int(i != 0):08X}" for i in range(8)]
    after = status(fd)
    assert before[2] == after[2] and before[3] < after[3]
    print("POSIX handoff verified", seen)


def check(fd, accounts=False):
    def run(command, expected=None):
        value = run_line(fd, command).strip()
        if expected is not None and value != expected:
            raise AssertionError((command, value, expected))
        return value

    installed = run("apps").split()
    if "stdprobe" in installed:
        installed.remove("stdprobe")
        check_std(run)
    assert sorted(installed) == sorted(COMMANDS)
    run("ls", "(empty)")
    check_bpfprof(run)
    check_pmshell(run)
    check_pmcpl(run)
    check_pmfile(run)
    check_spooler(run)
    check_generators(run)
    check_awk(run)
    check_m4(run)
    if accounts:
        check_accounts(run)
    check_console(run)


def check_console(run):
    run("sh -c tput -T vt510 clear | wc -c", "7")
    run("sh -c tput -T tablet reset | wc -c", "12")
    run("tput -T missing clear", "tput: missing: unknown terminal type")
    run("status", "3")
    run("proctest timer", "")
    run("status", "0")
    run("timeout 2 true", "")
    run("status", "0")
    run("timeout 0 false", "")
    run("status", "1")
    run("timeout 1 missing-utility", "timeout: missing-utility: not found")
    run("status", "127")
    # Include USB latency in the margin, but catch a full four-second sleep.
    for options, code, minimum in (("", 124, .2), ("-f ", 124, .2),
                                   ("-p ", 143, .2), ("-k .4 -s STOP ", 124, .6)):
        start = monotonic()
        run(f"timeout {options}.2 sleep 4", "")
        elapsed = monotonic() - start
        assert minimum <= elapsed < 4, (options, elapsed)
        run("status", str(code))
    # Hold eight children at once, hit EAGAIN, then reuse every slot.
    run("proctest slots", "")
    run("status", "0")
    run("sh -c echo hello" + " | cat" * 6 + " | wc -c", "6")
    run("status", "0")
    run("sh -c exit 17", "")
    run("status", "17")
    run('sh -c x="two words"; echo "$x" | wc -c', "10")
    run("status", "0")
    run("sh -c true & wait $!", "")
    run("status", "0")
    run("sh -c false & wait $!", "")
    run("status", "1")
    run("sh -c exec false", "")
    run("status", "1")
    run("sh -c missingxyz", "sh: missingxyz: not found")
    run("status", "127")
    run("sh -c echo $(echo hi)", "hi")
    run(r"sh -c printf 'a\nfoo\n.\ns/foo/bar/\np\nQ\n' | ed -s", "bar")
    run("status", "0")
    try:
        run(r"sh -c printf 'echo script\n' >/tmp/sc; sh /tmp/sc", "script")
        run("sh -c cat < /tmp/sc", "echo script")
        run(r"sh -c printf 'all:\n\t@echo built\n' >/tmp/mk", "")
        run("make -n -f /tmp/mk", "echo built")
        run("make -f /tmp/mk", "built")
        run("status", "0")
        run(r"sh -c printf 'all: a b\na:\n\t@echo A\nb:\n\t@echo B\n' >/tmp/mk", "")
        assert sorted(run("make -j 2 -f /tmp/mk").splitlines()) == ["A", "B"]
        run("status", "0")
    finally:
        run("rm -f /tmp/sc /tmp/mk")
    summary = "echo - Write arguments to standard output"
    run("man -k ^echo", summary)
    page = run("man echo")
    assert page.startswith(summary) and "SYNOPSIS" in page
    run("env PAGER=cat man echo", page)
    run("status", "0")
    queue, semaphore = run("proctest ipc").split()
    assert queue.isdecimal() and semaphore.isdecimal()
    delete = f"ipcrm -q {queue} -s {semaphore}"
    try:
        listing = run("ipcs")
        assert "Message Queues:" in listing and "Semaphores:" in listing
    finally:
        run(delete, "")
    run("status", "0")
    assert run(delete).count("IPC object not found") == 2
    run("status", "1")
    run(r"sh -c printf 'a\n\n\nb\n' | more -s", "a\n\nb")
    run("status", "0")
    try:
        run("put /tmp/initial first", "OK")
        run("sccs admin -i/tmp/initial /tmp/s.demo", "")
        run("status", "0")
        run("sccs val /tmp/s.demo", "")
        run("status", "0")
        run("sccs get -sp /tmp/s.demo", "first")
        run("status", "0")
    finally:
        run("rm -f /tmp/initial /tmp/s.demo")
    # An explicit PTY must never fall back to the boot console.
    run("write nobody pts/2")
    run("status", "1")
    run("proctest resize", "")
    run("status", "0")
    listing = run("env K=marker ps -ef")
    assert "[console]" in listing and "ps -ef" in listing and "marker" not in listing
    assert "child" in run("ps -el")
    timing = run("time false").splitlines()
    assert [line.split()[0] for line in timing] == ["real", "user", "sys"]
    run("status", "1")
    assert run("logger -t arm64 ready").endswith(" arm64: ready")
    assert run("ipcs").startswith("IPC status from POSIX service")
    assert " 1cr" in run("fuser /")
    run("env HOME=/tmp nohup true", "nohup: /tmp/nohup.out: appending output")
    try:
        run("status", "0")
        run("ls", "nohup.out")
    finally:
        run("rm nohup.out", "OK")
    for _ in range(2):
        run("proctest", "fork exec waitpid OK")
        run("status", "0")
        run("env -i K=value env", "K=value")
        run("env false", "")
        run("status", "1")
        run("nice true", "")
        run("status", "0")
        run("kill -0 1", "")
        run("status", "0")
        run("dltest", "dlopen TLS 41->43 OK")
        run("status", "0")
    assert {"C", "POSIX", "C.UTF-8", "ru_RU.UTF-8", "ru_RU.CP1251", "ru_RU.CP866",
            "ru_RU.ISO-8859-5", "ru_RU.KOI8-R"} <= set(run("locale -a").split())
    assert "UTF-8" in run("locale -m").split()
    run("LANG=ru_RU.UTF-8", "OK")
    try:
        run("locale charmap", "UTF-8")
        run("locale decimal_point", ",")
        run("LC_NUMERIC=C", "OK")
        run("locale decimal_point", ".")
        run("LC_NUMERIC=", "OK")
        run("LANG=invalid", "invalid locale")
        run("locale decimal_point", ",")
        run("put /tmp/r Привет мир", "OK")
        try:
            run("cat /tmp/r", "Привет мир")
            assert run("wc -m /tmp/r").split() == ["10", "/tmp/r"]
            assert run("wc -c /tmp/r").split() == ["19", "/tmp/r"]
            run("cut -c1-3 /tmp/r", "При")
            run("grep Привет /tmp/r", "Привет мир")
            run("sed s/мир/Ёж/ /tmp/r", "Привет Ёж")
            run("expr 41 + 1", "42")
        finally:
            run("rm /tmp/r")
        run("ls", "(empty)")
        run("uname -m", "aarch64")
        assert run("id -u").isdigit()
        assert "декабрь" in run("cal 12 2026")
        assert run("stty -g").startswith("dcpu32-v5:")
        start = monotonic()
        run("sleep 1.1", "")
        assert monotonic() - start >= 1.1
        run("status", "0")
        run("put calc 41+1", "OK")
        try:
            run("bc < /tmp/calc", "42")
        finally:
            run("rm calc", "OK")
        assert int(run("app-id libcrc.so")) > 0
        assert int(run("app-id libtable.so")) > 0
        run("put /tmp/in abcdefgh", "OK")
        try:
            run("find /tmp/in -exec echo {} ;", "/tmp/in")
            run("xargs echo < /tmp/in", "abcdefgh")
            run("cksum /tmp/in", "1095960684 8 /tmp/in")
            run("tr a-z A-Z < /tmp/in", "ABCDEFGH")
            run("status", "0")
            run("wc -c < /tmp/in", "8")
            run("tr a-z A-Z < /tmp/missing")
            run("status", "126")
            run("cp /tmp/in /tmp/copy")
            run("status", "0")
            run("chmod 600 /tmp/copy")
            run("status", "0")
            assert "copy" in run("ls -l /tmp")
            run("mv /tmp/copy /tmp/moved")
            run("cat /tmp/moved", "abcdefgh")
        finally:
            run("rm -f /tmp/in /tmp/copy /tmp/moved")
        run("ls", "(empty)")
    finally:
        run("LC_NUMERIC=", "OK")
        run("LANG=C.UTF-8", "OK")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--core-probe", choices=["mmutest", "el0test", "childtest", "apptest", "migrtest", "pairtest", "forkrun", "slotrun", "timertest", "boottimer", "bootbusy", "bootppi", "bootborrow", "bootroute", "bootwindow", "bootonce"], help="Check a cold handoff phase or the boot CPU timer and local interrupt state")
    parser.add_argument("--mixed-cores", action="store_true", help="Exercise paired and serial EL0 transfers on the same boot")
    parser.add_argument("--cpuprobe", action="store_true", help="Only check POSIX handoff on the three boot-cluster secondaries")
    parser.add_argument("--replace-grep", action="store_true", help="Install a freshly built grep")
    parser.add_argument("--replace-lib", action="store_true", help="Replace libcrc.so and verify cksum stays installed")
    parser.add_argument("--replace-table", action="store_true", help="Replace libtable.so without rebuilding its consumers")
    parser.add_argument("--accounts", action="store_true", help="Test newgrp and write with temporary files. Requires absent /data/etc")
    args = parser.parse_args()
    with connect() as device:
        if args.mixed_cores:
            # Exercise cold cluster startup before the ascending CPU sweep.
            for command in ("forkrun", "mmutest", "el0test", "childtest", "migrtest"):
                check_core_probe(device, command)
            previous = None
            for i in range(20):
                check_core_probe(device, "pairtest")
                check_core_probe(device, "forkrun")
                check_core_probe(device, "migrtest")
                if i % 5 == 0:
                    check_core_probe(device, "slotrun")
                    cpu = check_core_probe(device, "apptest")
                    if previous is not None and cpu != 4 + (previous + 1) % 4:
                        raise AssertionError((previous, cpu))
                    previous = cpu
            check_handoff(device)
            raise SystemExit(0)
        if args.core_probe:
            check_core_probe(device, args.core_probe)
            raise SystemExit(0)
        if args.cpuprobe:
            check_handoff(device)
            raise SystemExit(0)
        if args.replace_grep:
            replace(device, "grep", "wc")
        if args.replace_lib:
            replace(device, "libcrc.so", "cksum")
        if args.replace_table:
            app = run_line(device, "app-id cksum")
            replace(device, "libtable.so", "libcrc.so")
            assert run_line(device, "app-id cksum") == app
        check(device, args.accounts)
