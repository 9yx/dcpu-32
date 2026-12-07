#!/usr/bin/env python3
"""Compare guest C headers and optional archive exports with Issue 8 indices."""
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
    parser.add_argument("--archive", type=Path, help="check external declarations against the guest libc archive")
    parser.add_argument("--nm", default="llvm-nm", help="symbol reader for --archive")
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
    declarations = [node for node in tree["inner"]
                    if node["kind"] in {"FunctionDecl", "VarDecl"} and not node.get("isImplicit")]
    names = {node["name"] for node in declarations}
    names.update(re.findall(r"^#define (\w+)", compile("-E", "-dM"), re.MULTILINE))

    for label, required, provided in [("Headers", headers, present), ("Interface names", interfaces, names)]:
        found = len(required & provided)
        print(f"{label}: {found}/{len(required)} ({found / len(required):.1%})")
        if args.missing:
            print("Missing:", " ".join(sorted(required - provided)))

    if args.archive is not None:
        external = {node["name"]: node.get("mangledName", node["name"]) for node in declarations
                    if node["name"] in interfaces and node.get("storageClass") != "static"}
        table = subprocess.check_output([args.nm, "--format=posix", "--extern-only", "--defined-only",
                                         str(args.archive.absolute())], text=True)
        symbols = {fields[0] for line in table.splitlines()
                   if len(fields := line.split()) >= 3 and len(fields[1]) == 1}
        missing = [name for name, symbol in sorted(external.items()) if symbol not in symbols]
        print(f"Archive exports: {len(external) - len(missing)}/{len(external)} external Issue 8 declarations")
        if missing and args.missing:
            print("Missing exports:", " ".join(missing))
        return int(bool(missing))


if __name__ == "__main__":
    raise SystemExit(main())
