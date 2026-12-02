#!/usr/bin/env python3
"""Compare the guest's public C names with the Open Group Issue 8 HTML indices."""
import argparse
import json
from pathlib import Path
import re
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("headers", type=Path, help="local copy of idx/head.html")
    parser.add_argument("interfaces", type=Path, help="local copy of idx/functions.html")
    parser.add_argument("--clang", default="clang")
    parser.add_argument("--missing", action="store_true", help="list missing names")
    args = parser.parse_args()

    header_index = args.headers.read_text()
    headers = set(re.findall(r"&lt;([\w./-]+\.h)&gt;", header_index))
    header_links = re.findall(r'href="\.\./basedefs/[^"]+\.h\.html"', header_index)
    index = args.interfaces.read_text()
    interfaces = set(re.findall(r'href="\.\./functions/[^"]+"[^>]*><i>(\w+)</i>(?:\(\))?</a>', index))
    total = re.search(r"<i>(\d+) Interfaces</i>", index)
    if not headers or len(headers) != len(header_links) or not total or len(interfaces) != int(total[1]):
        parser.error("unrecognized or incomplete Open Group indices")

    include = Path(__file__).resolve().parents[1] / "os/user/include"
    present = {name for name in headers if (include / name).is_file()}
    source = "".join(f"#include <{name}>\n" for name in sorted(present))
    flags = [args.clang, "-m32", "-std=c11", "-ffreestanding", "-nostdinc",
             "-D_POSIX_C_SOURCE=202405L", "-D_XOPEN_SOURCE=800", "-I", str(include), "-x", "c"]

    def compile(*options):
        return subprocess.check_output([*flags, *options, "-"], input=source, text=True)

    tree = json.loads(compile("-fsyntax-only", "-Xclang", "-ast-dump=json"))
    names = {node["name"] for node in tree["inner"]
             if node["kind"] in {"FunctionDecl", "VarDecl"} and not node.get("isImplicit")}
    names.update(re.findall(r"^#define (\w+)", compile("-E", "-dM"), re.MULTILINE))

    for label, required, provided in [("Headers", headers, present), ("Interface names", interfaces, names)]:
        found = len(required & provided)
        print(f"{label}: {found}/{len(required)} ({found / len(required):.1%})")
        if args.missing:
            print("Missing:", " ".join(sorted(required - provided)))


if __name__ == "__main__":
    main()
