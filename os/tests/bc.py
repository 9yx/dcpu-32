"""Exercise the guest bc arithmetic and input sources in both filesystem profiles."""
from io import BytesIO
from pathlib import Path
from subprocess import run
from tempfile import TemporaryDirectory
import sys
import tarfile

emulator, direct, ninep, binaries = sys.argv[1:]
bins = Path(binaries)

script = br"""set -e
bc /setup /second </input
bc /stop /missing </dev/null
bc </loops
bc </functions
bc /quit-block </dev/null
if bc /missing </dev/null; then exit 31; fi
if printf '1/0\n' | bc; then exit 32; fi
if printf '1.2.3\n' | bc; then exit 33; fi
if printf 'a[2048]\n' | bc; then exit 34; fi
if printf 'f()\n' | bc; then exit 35; fi
printf 'bc passed\n'
"""

power = str(10**75).encode()
expected = (
    b"$ sh /checks\n"
    b"18446744073709551616\n"
    b"2.000\n512\n4\n.125\n.00008\n1.4142\n3\n4\n.125\n"
    b" 01 15 24.10 00\n"
    + power[:69] + b"\\\n" + power[69:] + b"\n"
    b"quit worked\n"
    b"6\n4\n3\n3.00\n5.00\n6\n"
    b"19\n12\n0\n21\n7\n0\n7\n1\n8\n3628800\n7\n9\n10\n16\nfunction\n0\n"
    b"bc: /missing: cannot open input\n"
    b"bc: division by zero\n"
    b"bc: invalid digit for input base\n"
    b"bc: number out of range\n"
    b"bc: invalid function call\n"
    b"bc passed\n$ exit $?\nconsole: stopped\n"
)
with TemporaryDirectory() as temporary:
    directory = Path(temporary)
    volume = directory / "bc.ustar"
    events = directory / "uart.events"
    with tarfile.open(volume, "w", format=tarfile.USTAR_FORMAT) as archive:
        entry = tarfile.TarInfo("bin")
        entry.type, entry.mode = tarfile.DIRTYPE, 0o755
        archive.addfile(entry)
        files = [(f"bin/{name}", (bins / name).read_bytes(), 0o755)
                 for name in ("sh", "bc", "printf")]
        files.extend([
            ("checks", script, 0o644),
            ("setup", b"a=18446744073709551615\nscale=3\n", 0o644),
            ("second", b"a += 1\na\n/* a multi-line\ncomment */ if(1) { 6/3 }\n", 0o644),
            ("input", br"""2^3^2
-2^2
2^-3
scale=4;4.001%1.2
scale=2;sqrt(2.0000)
length(.001)
scale(1.2300)
ibase=2;.001
ibase=A;obase=25;1024.40
obase=A;10^\
75
""", 0o644),
            ("loops", br"""s=0
for(i=0;i<5;i++) {
    if(i==4) break
    s+=i
}
s;i
j=0; while(j<3) j+=1
j
a=3.00; a++; ++a
n=0
for(i=0;i<2;++i) {
    for(j=0;j<4;++j) {
        if(j==3) break
        n+=1
    }
}
n
""", 0o644),
            ("functions", br"""a[0]=7; a[2047]=19; a[1.9]=12; a[2047]; a[1]; a[2]
define f(a[],x) {
    auto y[],z
    a[0]+=x
    y[3]=11
    z+=1
    return(a[0]+y[3]+z-1)
}
f(a[],3); a[0]; y[3]
i=0; a[i++]++; i; a[0]
define p(n) {
    if(n<=1) return(1)
    return(n*p(n-1))
}p(10)
define q() {
    return(x)
}
define h(x) {
    return(q())
}
x=9; h(7); x
define g() {
    ibase=16
    return(10)
}
g(); ibase; ibase=A
define r() {
    while(1) {
        "function
"
        return()
    }
}
r()
""", 0o644),
            ("quit-block", b"if(0) { quit; 98\n99\n", 0o644),
            ("stop", b'"quit worked\n"\nquit\n99\n', 0o644),
        ])
        for name, data, mode in files:
            entry = tarfile.TarInfo(name)
            entry.size, entry.mode = len(data), mode
            archive.addfile(entry, BytesIO(data))
    events.write_text("".join(f"0 rx {byte}\n" for byte in b"sh /checks\nexit $?\n"))
    for image in direct, ninep:
        result = run([emulator, "run", image, "180000000", "--ram-mib", "16",
                      "--disk-ro", volume, "--events", events], capture_output=True, timeout=30)
        assert result.returncode == 0 and b"Halted " in result.stderr, result
        assert result.stdout == expected, (image, result.stdout, expected, result.stderr)
print("Guest bc arithmetic, control flow, functions and input passed in both filesystem profiles")
