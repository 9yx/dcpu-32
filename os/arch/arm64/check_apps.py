"""Exercise guest utilities through a paired tablet with an empty /tmp."""
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
import re

from usb_debug import connect, run_line


def check(fd):
    def run(command, expected=None):
        output = StringIO()
        with redirect_stdout(output):
            run_line(fd, command)
        value = output.getvalue().strip()
        print(command, repr(value))
        if expected is not None and value != expected:
            raise AssertionError((command, value, expected))
        return value

    registry = Path(__file__).resolve().parents[2] / "programs/src/tablet.rs"
    names = re.findall(r' = "([a-z]+)",', registry.read_text())
    assert sorted(run("apps").split()) == sorted(names)
    run("ls", "(empty)")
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
            run("rm /tmp/r", "OK")
    finally:
        run("LC_NUMERIC=", "OK")
        run("LANG=C.UTF-8", "OK")


if __name__ == "__main__":
    with connect() as device:
        check(device)
