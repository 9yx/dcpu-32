#!/usr/bin/env python3
"""Compare architectural step traces from the native Rust CLI and Lean model."""
import argparse
from dataclasses import dataclass
from pathlib import Path
import random
import struct
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
FIELDS = ("pc kernel ie phase A B C X Y Z I J R8 R9 R10 EX ZERO TP L SP "
          "tvec epc estatus cause badaddr ptbr asid usp ip ksp tag pa width value").split()
MASK = (1 << 32) - 1


@dataclass
class Case:
    name: str
    source: str
    final: dict[str, int]
    events: tuple = ()
    witnesses: tuple = ()  # Required intermediate rows, in order.
    sectors: int = 0
    readonly: bool = False
    rows: int | None = None


def random_alu():
    """Independent integer oracle after each R-format operation."""
    rng = random.Random(0xDC32)
    edge = [0, 1, 31, 32, 33, 0x7fffffff, 0x80000000, MASK]
    signed = lambda n: n if n < 1 << 31 else n - (1 << 32)
    cases = [(a, b) for a in edge for b in edge]
    cases += [(rng.getrandbits(32), rng.getrandbits(32)) for _ in range(16)]
    program, checks = [], []
    pc = 0
    for a, b in cases:
        x, y = signed(a), signed(b)
        q = (abs(x) // abs(y)) * (-1 if (x < 0) != (y < 0) else 1) if y else 0
        k = b & 31
        results = {
            "ADD": a+b, "SUB": a-b, "MUL": a*b, "MULHU": a*b >> 32, "MULHS": x*y >> 32,
            "DIVU": a//b if b else MASK, "DIVS": q if b else MASK,
            "REMU": a%b if b else a, "REMS": x-q*y if b else a,
            "AND": a&b, "BOR": a|b, "XOR": a^b, "SHL": a<<k, "SHR": a>>k, "ASR": x>>k,
            "SLTU": int(a<b), "SLTS": int(x<y),
        }
        program.extend([f"LI A,{a}", f"LI B,{b}"])
        pc += 16
        for opcode, result in results.items():
            program.append(f"{opcode} C,A,B")
            pc += 4
            checks.append({"pc": pc, "C": result & MASK})
    count = 21*len(cases)+1
    return Case("integer-oracle", "\n".join(program+["HALT"]),
                {"pc": count*4, "phase": 2}, witnesses=tuple(checks), rows=count)


def suite():
    yield Case("carry-rom", ".word 0x4833ffff,0x48700001,0x04804000,0x40c84000,0xc8000000",
               {"pc": 20, "phase": 2, "A": MASK, "B": 1, "C": 0, "X": 1}, rows=5)
    yield Case("call-rom", ".word 0x9c000001,0xc8000000,0x48700011,0xa3380000",
               {"pc": 8, "phase": 2, "L": 4, "B": 17}, rows=4)
    yield random_alu()
    yield Case("signed-field-limits", """
        LI A,0x80007f80
        LI B,0x21000
        STW A,[B-131072]
        LDBS C,[B-131072]
        LDBS X,[B-131071]
        LDHS Y,[B-131072]
        LDHS Z,[B-131070]
        ADDI I,ZERO,-131072
        ADDI J,ZERO,131071
        HALT
    """, {"phase": 2, "C": 0xffffff80, "X": 127, "Y": 0x7f80,
          "Z": 0xffff8000, "I": 0xfffe0000, "J": 131071})
    # Branch from address zero using the most negative encoded word displacement.
    for name, word, width in [("beq", 0x80020000, 18), ("jal", 0x9e000000, 26)]:
        target = (4 - 4 * (1 << (width - 1))) & MASK
        link = 4 if name == "jal" else 0
        yield Case(f"{name}-minimum-displacement", f".word {word}",
                   {"phase": 3, "cause": 10, "epc": target, "badaddr": target, "L": link},
                   witnesses=({"phase": 0, "pc": target, "L": link},), rows=2)
    # Both virtual addresses map RX to the same physical word. The handler
    # overwrites the word in K after the first U fetch has warmed the cache.
    for name, replacement, final, extra in [
        ("fencei-alias-new-code", 0x48300013,
         {"A": 19, "cause": 1, "epc": 0x401008, "badaddr": 0},
         ({"pc": 0x401004, "kernel": 0, "A": 19},)),
        ("fencei-alias-illegal", 0xffffffff,
         {"A": 7, "cause": 2, "epc": 0x401000, "badaddr": 0xffffffff},
         ()),
    ]:
        yield Case(name, f"""
            LI A,handler
            CSRW TVEC,A
            LI A,0x1000
            CSRW PTBR,A
            LI A,0x400000
            CSRW EPC,A
            CSRW ESTATUS,ZERO
            TLBI
            ERET
    .org 0x100
    handler:
            ADDI R8,R8,1
            ADDI X,ZERO,1
            BNE R8,X,done
            LI B,0x3000
            LI C,{replacement}
            STW C,[B]
            FENCEI
            LI B,0x401000
            CSRW EPC,B
            ERET
    done:   HALT
    .org 0x1004
            .word 0x2001
    .org 0x2000
            .word 0x301b,0x301b
    .org 0x3000
            ADDI A,ZERO,7
            SYS
        """, {"phase": 2, "R8": 2, **final}, witnesses=(
            {"pc": 0x400004, "kernel": 0, "A": 7},
            {"pc": 0x100, "cause": 1, "epc": 0x400008},
            {"tag": 1, "pa": 0x3000, "width": 4, "value": replacement},
            {"pc": 0x124, "kernel": 1, "tag": 0},
            {"pc": 0x401000, "kernel": 0, "A": 7},
            *extra,
        ))
    yield Case("cas-register-aliases", """
        ADDI A,ZERO,0x1000
        ADDI B,ZERO,0x2468
        STW A,[A]
        CAS A,A,B
        CAS A,A,B
        ADDI I,ZERO,0x1000
        CAS B,I,B
        CAS B,I,I
        LDW X,[I]
        STW ZERO,[I]
        CAS ZERO,I,B
        LDW C,[I]
        HALT
    """, {"pc": 52, "phase": 2, "A": 0x2468, "B": 0x2468,
          "C": 0x2468, "X": 0x1000, "ZERO": 0}, witnesses=(
        {"pc": 16, "A": 0x1000, "tag": 1, "pa": 0x1000, "width": 4, "value": 0x2468},
        {"pc": 20, "A": 0x2468, "tag": 0},
        {"pc": 28, "B": 0x2468, "tag": 1, "pa": 0x1000, "width": 4, "value": 0x2468},
        {"pc": 32, "B": 0x2468, "tag": 1, "pa": 0x1000, "width": 4, "value": 0x1000},
        {"pc": 44, "ZERO": 0, "tag": 1, "pa": 0x1000, "width": 4, "value": 0x2468},
    ), rows=13)
    yield Case("memory-branches", """
        NOP
        LI A,0x8000ffff
        LI B,0x1000
        STW A,[B]
        LDW C,[B]
        CAS C,B,ZERO
        CAS C,B,A
        STB A,[B]
        STH A,[B+2]
        LDHU X,[B+2]
        LDHS Y,[B+2]
        LDBU Z,[B]
        LDBS I,[B]
        LDW J,[B]
        ADDI R8,ZERO,-1
        ANDI R8,R8,0x3ffff
        ORI R8,R8,0x20000
        XORI R8,R8,0x20001
        FENCE
        FENCEI
        BEQ I,Y,ok1
        HALT
  ok1:  BNE I,Z,ok2
        HALT
  ok2:  BLTU Z,I,ok3
        HALT
  ok3:  BGEU I,Z,ok4
        HALT
  ok4:  BLTS I,Z,ok5
        HALT
  ok5:  BGES Z,I,ok6
        HALT
  ok6:  JMP ok7
        HALT
  ok7:  AUIPC R9,0
        ADDI R10,ZERO,42
        HALT
    """, {"phase": 2, "X": 65535, "Y": MASK, "Z": 255, "I": MASK, "J": 0xffff00ff,
          "R8": 0x1fffe, "R10": 42, "C": 0}, witnesses=(
              {"tag": 1, "pa": 4096, "width": 4, "value": 0},
              {"tag": 1, "pa": 4096, "width": 1, "value": 255}))
    yield Case("uart-irq-wfi", """
        LI A,0xffff2000
        LI B,0xffff0000
        LI C,handler
        CSRW TVEC,C
        ADDI X,ZERO,2
        STW X,[B+12]
        ADDI X,ZERO,1
        STW X,[A+12]
        CSRW STATUS,X
        WFI
        HALT
   handler: CSRR R8,CAUSE
        LDW Y,[A]
        STW Y,[A+4]
        ERET
    """, {"pc": 56, "phase": 2, "R8": 0x80000000, "Y": 255, "ie": 1, "ip": 0},
        events=((13, "rx", 255),), witnesses=(
            {"phase": 1, "pc": 52}, {"cause": 0x80000000, "epc": 52, "ip": 2},
            {"tag": 3, "pa": 0xffff2004, "value": 255}), rows=19)
    yield Case("uart-overflow-fifo-and-ack", """
        LI A,0xffff2000
        LI B,0xffff0000
        LI C,2
        STW C,[B+12]
        LI X,1
        STW X,[A+12]
        LDW R8,[A+8]
        LDW R9,[B+16]
        STW C,[B+20]
        LDW R10,[A+8]
        LDW EX,[B+16]
        LDW J,[A]
        LI I,255
  pop:  LDW Y,[A]
        ADDI I,I,-1
        BNE I,ZERO,pop
        LDW Z,[A]
        LDW C,[A+8]
        HALT
    """, {"phase": 2, "R8": 7, "R9": 2, "R10": 3, "EX": 2, "J": 0,
          "Y": 255, "Z": MASK, "C": 2, "ip": 0},
        events=tuple((0, "rx", byte) for byte in range(256)) + ((0, "rx", 77),),
        witnesses=tuple({"tag": 2, "pa": 0xffff2000, "value": byte}
                        for byte in [*range(256), MASK]))
    yield Case("irq-ack-with-three-pending-sources", """
        LI A,0xffff0000
        LI B,0xffff1000
        LI C,0xffff2000
        LI X,0xffff3000
        LI I,1
        STW I,[B+16]
        STW I,[C+12]
        STW I,[X+20]
        LI J,3
        STW J,[X+8]
        LDW R8,[A+8]
        LDW R9,[A+16]
        LI J,6
        STW J,[A+12]
        LDW R10,[A+16]
        STW I,[A+20]
        LDW EX,[A+8]
        LI J,4
        STW J,[A+20]
        LDW Y,[A+16]
        LI J,2
        STW J,[A+20]
        LDW Z,[A+16]
        LDW I,[C]
        LDW J,[A+16]
        HALT
    """, {"phase": 2, "R8": 7, "R9": 0, "R10": 6, "EX": 6,
          "Y": 2, "Z": 2, "I": 91, "J": 0, "ip": 0},
        events=((0, "rx", 91),), sectors=1)
    timer_uart = """
        LUI A,0x3fffc0
        LUI B,0x3fffc4
        LUI C,0x3fffc8
        ADDI X,ZERO,3
        STW X,[A+12]
        ADDI X,ZERO,1
        STW X,[C+12]
        STW X,[B+8]
        STW X,[B+16]
        LDW R8,[A+16]
        LDW Y,[C]
        LDW Z,[C]
        LDW R9,[A+16]
        STW X,[A+20]
        LDW R10,[A+16]
        HALT
    """
    for name, first_events in [
        ("timer-before-uart-at-boundary", ((9, "tick", 1), (9, "rx", 0x51))),
        ("uart-before-timer-at-boundary", ((9, "rx", 0x51), (9, "tick", 1))),
    ]:
        yield Case(name, timer_uart,
                   {"phase": 2, "R8": 3, "Y": 0x51, "Z": 0x82, "R9": 1, "R10": 0, "ip": 0},
                   events=first_events + ((9, "rx", 0x82),), rows=16)
    timer_wrap = """
        LI A,0xffff1000
        LI B,0xffff0000
        ADDI C,ZERO,1
        STW C,[B+12]
        ADDI X,ZERO,2
        STW X,[A+8]
        STW C,[A+16]
        LDW Y,[A]
        LDW Z,[A+4]
        LDW I,[A+20]
        CSRR J,IP
        STW C,[B+20]
        HALT
    """
    for name, ticks in [("timer-wrap", (1, 1)), ("timer-wrap-coalesced", (2,))]:
        yield Case(name, timer_wrap, {"phase": 2, "Y": 0, "Z": 0, "I": 2, "J": 1, "ip": 0},
                   events=((0, "tick", (1 << 64) - 2),) + tuple((9, "tick", tick) for tick in ticks),
                   rows=15)
    yield Case("timer-snapshot-across-low-word-wrap", """
        LUI A,0x3fffc4
        LDW X,[A]
        LDW Y,[A+4]
        LDW I,[A]
        LDW J,[A+4]
        HALT
    """, {"phase": 2, "X": MASK, "Y": 0, "I": 0, "J": 1},
        events=((0, "tick", MASK), (2, "tick", 1)), rows=6)
    yield Case("disk-roundtrip", """
        LI A,0xffff3000
        LI B,0xcafef00d
        ADDI C,ZERO,1
        ADDI X,ZERO,2
        STW B,[A+0x3fc]
        STW X,[A+8]
        STW C,[A+24]
        STW ZERO,[A+0x3fc]
        STW C,[A+8]
        LDW I,[A+0x3fc]
        LDW Y,[A+0x10]
        LDW Z,[A+0x0c]
        HALT
    """, {"phase": 2, "I": 0xcafef00d, "Y": 0, "Z": 5}, sectors=1, rows=15)
    disk_middle = """
        LI A,0xffff3000
        ADDI B,ZERO,1
        ADDI C,ZERO,2
        STW B,[A+4]
        LI X,0x13579bdf
        LI Y,0xfedcba98
        STW X,[A+0x200]
        STW Y,[A+0x3fc]
        STW C,[A+8]
        LDW R8,[A+16]
        LDW R9,[A+12]
        STW B,[A+24]
        STW ZERO,[A+4]
        STW B,[A+8]
        LDW X,[A+0x3fc]
        STW B,[A+24]
        STW C,[A+4]
        STW B,[A+8]
        LDW Y,[A+0x200]
        STW B,[A+24]
        STW B,[A+4]
        STW B,[A+8]
        LDW I,[A+0x200]
        LDW J,[A+0x3fc]
        LDW R10,[A+16]
        HALT
    """
    neighbors = {"phase": 2, "X": 0, "Y": 0, "R10": 0}
    yield Case("disk-sector-boundaries", disk_middle,
               {**neighbors, "I": 0x13579bdf, "J": 0xfedcba98, "R8": 0, "R9": 5}, sectors=3)
    yield Case("disk-read-only-write", disk_middle,
               {**neighbors, "I": 0, "J": 0, "R8": 3, "R9": 7}, sectors=3, readonly=True)
    yield Case("disk-sparse-high-lba", """
        LI A,0xffff3000
        LI B,1
        LI C,2
        STW B,[A+4]
        LI X,0x44332211
        STW X,[A+512]
        STW C,[A+8]
        STW B,[A+24]

        STW B,[A+32]
        LI X,0x88776655
        STW X,[A+512]
        STW C,[A+8]
        STW B,[A+24]
        LI X,3
        STW X,[A+8]
        LDW R10,[A+16]
        STW B,[A+24]

        STW ZERO,[A+32]
        STW B,[A+8]
        LDW Y,[A+512]
        STW B,[A+24]
        STW B,[A+32]
        STW B,[A+8]
        LDW Z,[A+512]
        LDW I,[A+4]
        LDW J,[A+32]
        LDW R8,[A]
        LDW R9,[A+28]
        HALT
    """, {"phase": 2, "Y": 0x44332211, "Z": 0x88776655, "I": 1, "J": 1,
          "R8": 2, "R9": 1, "R10": 0}, sectors=(1 << 32) + 2)
    yield Case("disk-busy-command-fault", """
        LUI A,0x3fffcc
        ADDI B,ZERO,3
        STW B,[A+8]
        LDW X,[A+12]
        ADDI B,ZERO,1
        STW B,[A+8]
    """, {"phase": 3, "pc": 20, "epc": 20, "cause": 12,
          "badaddr": 0xffff3008, "X": 5, "tag": 0},
        witnesses=({"tag": 3, "pa": 0xffff3008, "value": 3},),
        sectors=1, rows=6)
    yield Case("disk-range-ack-and-flush", """
        LI A,0xffff3000
        LI B,0xffff0000
        LI C,1
        LI X,4
        STW X,[B+12]
        STW C,[A+20]
        STW C,[A+32]
        LI X,0x12345678
        STW X,[A+512]
        STW C,[A+8]
        LDW R8,[A+16]
        LDW R9,[B+16]
        STW C,[A+24]
        LDW R10,[A+16]
        LDW EX,[B+16]
        LDW I,[A+512]
        LI C,3
        STW C,[A+8]
        LDW Y,[A+16]
        LDW Z,[B+16]
        LDW J,[A+32]
        HALT
    """, {"phase": 2, "R8": 2, "R9": 4, "R10": 2, "EX": 0,
          "I": 0x12345678, "Y": 0, "Z": 4, "J": 1, "ip": 4}, sectors=1)
    yield Case("cow-asid-sys-privilege", """
        LI A,handler
        CSRW TVEC,A
        LI A,0x1000
        CSRW PTBR,A
        ADDI A,ZERO,7
        CSRW ASID,A
        LI SP,0x9000
        LI A,0xfffffff1
        CSRW USP,A
        LI B,0x00401000
        LI A,0x00400000
        CSRW EPC,A
        LI A,0xfeedface
        ERET
    handler:
        CSRR C,CAUSE
        ADDI X,ZERO,9
        BEQ C,X,cow
        ADDI X,ZERO,1
        BEQ C,X,switch
        HALT
    cow:
        LI X,0x4000
        LDW R10,[X]
        LI X,0x5000
        STW R10,[X]
        LI X,0x2004
        LI Y,0x5017
        STW Y,[X]
        TLBI
        ERET
    switch:
        LI X,0x6000
        CSRW PTBR,X
        ADDI X,ZERO,8
        CSRW ASID,X
        LI X,0x00400000
        CSRW EPC,X
        ERET
        .org 0x1004
        .word 0x2001
        .org 0x2000
        .word 0x301b,0x4013
        .org 0x3000
        STW A,[B]
        LDW R8,[B]
        SYS
        .org 0x4000
        .word 0x12345678
        .org 0x6004
        .word 0x7001
        .org 0x7000
        .word 0x801b,0x4013
        .org 0x8000
        LDW R9,[B]
        CSRR A,STATUS
    """, {"phase": 2, "kernel": 1, "cause": 3, "badaddr": 0xb4000000, "epc": 0x400004,
          "R8": 0xfeedface, "R9": 0x12345678, "R10": 0x12345678, "asid": 8,
          "usp": 0xfffffff1, "SP": 0x9000}, witnesses=(
              {"kernel": 0, "pc": 0x400000, "SP": 0xfffffff1, "ie": 1},
              {"cause": 9, "badaddr": 0x401000, "epc": 0x400000, "kernel": 1},
              {"tag": 1, "pa": 0x5000, "value": 0xfeedface}, {"cause": 1, "epc": 0x40000c}))
    yield from user_protection_cases()
    yield from user_jump_table_cases()
    for name, code, cause, bad in [
        ("reserved", ".word 0xb0000001", 2, 0xb0000001),
        ("readonly-csr-write", "CSRW CAUSE,A", 2, 0xb8000004),
        ("unaligned-store", "STW A,[ZERO+1]", 6, 1),
        ("unaligned-jalr", "JALR L,ZERO,3", 4, 3),
        ("unmapped", "LI A,0x04000000\nLDW B,[A]", 11, 0x04000000),
    ]:
        yield Case(name, code, {"phase": 3, "cause": cause, "badaddr": bad, "L": 0})


def user_image(user, handler="HALT", pte=0x4013, tvec="handler", extra="", before_enter="", code_pte=0x301b):
    """Boot a U task at VA 0x400000, mapping code, data, and banked stacks."""
    return f"""
        LI A,{tvec}
        CSRW TVEC,A
        LI SP,0x9000
        LI A,0xfffffff1
        CSRW USP,A
        LI A,0x1000
        CSRW PTBR,A
        ADDI A,ZERO,7
        CSRW ASID,A
        LI B,0x401000
        LI A,0x400000
        CSRW EPC,A
        ADDI A,ZERO,1
        ADDI C,ZERO,2
        {before_enter}
        ERET
        .org 0x100
    handler: {handler}
        .org 0x1004
        .word 0x2001
        .org 0x2000
        .word {code_pte},{pte}
        .org 0x3000
        {user}
        {extra}
    """


def user_jump_table_cases():
    link = 0x13572468

    def image(key, table_pte=0x4013, first=0x400080):
        return user_image(f"""
            LI L,{link}
            LI A,{key}
            ADDI A,A,2
            ADDI C,ZERO,3
            BGEU A,C,outside
            ADD A,A,A
            ADD A,A,A
            ADD B,B,A
            LDW X,[B]
            JALR ZERO,X,0
        outside:
            ADDI R8,ZERO,99
            SYS
            .org 0x3080
            ADDI R8,ZERO,10
            SYS
            .org 0x3090
            ADDI R8,ZERO,30
            SYS
        """, pte=table_pte, extra=f".org 0x4000\n.word {first},0x400030,0x400090")

    for key, name, target, result in [
        (-2, "first", 0x400080, 10), (-1, "hole", 0x400030, 99), (0, "last", 0x400090, 30),
    ]:
        yield Case(f"user-jump-table-{name}", image(key),
                   {"phase": 2, "cause": 1, "epc": target + 8, "L": link, "R8": result},
                   witnesses=(
                       {"pc": 0x40002c, "kernel": 0, "B": 0x401000 + 4 * (key + 2), "X": target},
                       {"pc": target, "kernel": 0, "X": target, "L": link, "tag": 0},
                   ))
    # Each rejected key must reach the default without touching the unmapped table.
    for key, name in [(-3, "below"), (1, "above"), (-(1 << 31), "min"), ((1 << 31) - 1, "max")]:
        yield Case(f"user-jump-table-{name}", image(key, table_pte=0),
                   {"phase": 2, "cause": 1, "epc": 0x400038, "L": link, "R8": 99, "X": 0},
                   witnesses=({
                       "pc": 0x400030, "kernel": 0, "A": (key + 2) & MASK, "B": 0x401000,
                   },))
    yield Case("user-jump-table-unaligned-target", image(-2, first=0x400081),
               {"phase": 2, "cause": 4, "epc": 0x40002c, "badaddr": 0x400081, "L": link},
               witnesses=({"pc": 0x40002c, "kernel": 0, "X": 0x400081},))
    yield Case("user-jump-table-unmapped-target", image(-2, first=0x404000),
               {"phase": 2, "cause": 7, "epc": 0x404000, "badaddr": 0x404000, "L": link},
               witnesses=({"pc": 0x404000, "kernel": 0, "L": link, "tag": 0},))


def user_protection_cases():
    yield Case("user-timer-preemption", user_image("ADDI J,ZERO,17\nSYS", before_enter="""
        LI Y,0xffff0000
        LI Z,0xffff1000
        ADDI X,ZERO,1
        STW X,[Y+12]
        STW X,[Z+8]
        STW X,[Z+16]
    """, handler="""
        CSRR I,CAUSE
        BEQ I,X,done
        STW X,[Y+20]
        ERET
    done: HALT
    """), {"phase": 2, "cause": 1, "J": 17, "ip": 0}, events=((29, "tick", 1),),
        witnesses=({"kernel": 0, "pc": 0x400000, "J": 0, "ip": 0},
                   {"kernel": 1, "epc": 0x400000, "cause": 0x80000000, "J": 0, "ip": 1},
                   {"kernel": 0, "pc": 0x400000, "ip": 0}))
    yield Case("kernel-wfi-masked", """
        LI B,0xffff0000
        LI A,0xffff2000
        ADDI C,ZERO,2
        STW C,[B+12]
        ADDI X,ZERO,1
        STW X,[A+12]
        WFI
        CSRR Y,IP
        LDW J,[A]
        HALT
    """, {"phase": 2, "cause": 0, "J": 11, "Y": 2, "ie": 0, "ip": 0},
        events=((9,"rx",11),), witnesses=({"phase": 1, "ip": 0}, {"phase": 0, "ip": 2}), rows=12)
    yield Case("wfi-without-unmasked-source", """
        LI A,0xffff1000
        ADDI C,ZERO,1
        STW C,[A+16]
        WFI
        .word 0xffffffff
    """, {"phase": 1, "cause": 0, "ie": 0, "ip": 0})
    # The timer is pending in both runs. The controller mask decides whether
    # the step at 0x80 takes an IRQ before decode or sees the invalid word.
    timer_before_decode = """
        LI A,handler
        CSRW TVEC,A
        LI A,0xffff1000
        LI B,0xffff0000
        ADDI C,ZERO,1
        STW {mask},[B+12]
        STW C,[A+16]
        JMP enable
        .org 0x7c
    enable:
        CSRW STATUS,C
        .word 0xffffffff
        CSRR Z,STATUS
        HALT
        .org 0x100
    handler:
        CSRR R8,CAUSE
        CSRR R9,ESTATUS
        CSRR R10,EPC
        CSRR I,BADADDR
        STW C,[B+20]
        ADDI X,R10,4
        CSRW EPC,X
        ERET
    """
    yield Case("kernel-irq-before-decode", timer_before_decode.format(mask="C"),
        {"phase": 2, "pc": 0x8c, "kernel": 1, "ie": 1, "ip": 0, "Z": 3, "I": 0,
         "R8": 0x80000000, "R9": 3, "R10": 0x80}, witnesses=(
            {"pc": 0x80, "phase": 0, "kernel": 1, "ie": 1, "ip": 1},
            {"pc": 0x100, "phase": 0, "kernel": 1, "ie": 0, "epc": 0x80,
             "estatus": 3, "cause": 0x80000000, "badaddr": 0, "tag": 0},
            {"pc": 0x84, "phase": 0, "kernel": 1, "ie": 1, "ip": 0}))
    yield Case("kernel-masked-source-decode-fatal", timer_before_decode.format(mask="ZERO"),
        {"phase": 3, "pc": 0x80, "epc": 0x80, "estatus": 3, "kernel": 1, "ie": 0,
         "ip": 0, "cause": 2, "badaddr": 0xffffffff})
    # Map the same VA to different data with a distinct or colliding TLB slot.
    # Reuse ASID 7 with root 0x5000, flush it, then revoke V and flush again.
    asid_user = """
        LDW R8,[B]
        SYS
        LDW R9,[B]
        SYS
        LDW R10,[B]
        SYS
        LDW EX,[B]
    """
    asid_handler = """
        CSRR Y,CAUSE
        ADDI Z,ZERO,8
        BEQ Y,Z,done
        ADDI X,X,1
        ADDI Z,ZERO,1
        BEQ X,Z,second
        ADDI Z,ZERO,2
        BEQ X,Z,reuse
        LI Y,0x7004
        STW ZERO,[Y]
        TLBI
        ERET
    second:
        LI Y,0x5000
        CSRW PTBR,Y
        ADDI Y,ZERO,{second_asid}
        CSRW ASID,Y
        ERET
    reuse:
        ADDI Y,ZERO,7
        CSRW ASID,Y
        TLBI
        ERET
    done: HALT
    """
    asid_pages = """
        .org 0x4000
        .word 0x11111111
        .org 0x5004
        .word 0x7001
        .org 0x6000
        .word 0x22222222
        .org 0x7000
        .word 0x301b,0x6013
    """
    for name, second_asid in [("asid-reuse-and-revoke", 8), ("asid-collision-and-revoke", 263)]:
        yield Case(name, user_image(asid_user, handler=asid_handler.format(second_asid=second_asid),
            extra=asid_pages), {"phase": 2, "X": 3, "cause": 8, "badaddr": 0x401000, "asid": 7,
                                "R8": 0x11111111, "R9": 0x22222222, "R10": 0x22222222, "EX": 0})
    yield Case("user-cas-rights-before-compare", user_image("""
        CAS A,B,C
        CAS A,B,C
        LDW R10,[B]
        SYS
    """, handler="""
        CSRR X,CAUSE
        ADDI Y,ZERO,1
        BEQ X,Y,end
        LI X,0x2004
        LI Y,0x4017
        STW Y,[X]
        TLBI
        ERET
    end: HALT
    """), {"phase": 2, "A": 0, "R10": 2, "cause": 1}, witnesses=(
        {"cause": 9, "epc": 0x400000, "badaddr": 0x401000, "A": 1, "tag": 0},
        {"pc": 0x400004, "A": 0, "tag": 0},
        {"pc": 0x400008, "A": 0, "tag": 1, "pa": 0x4000, "value": 2}))
    yield Case("handler-fetch-fatal", user_image("SYS", tvec="0x4000000"),
               {"cause": 10, "phase": 3, "badaddr": 0x4000000, "epc": 0x4000000},
               witnesses=({"cause": 1, "phase": 0, "epc": 0x400004, "pc": 0x4000000},))
    for name, ins, pte, cause, bad, epc, link in [
        ("user-privileged", "CSRR A,IP", 0x4013, 3, 0xb4000009, 0x400000, 0),
        ("user-illegal", ".word 0xb0000001", 0x4013, 2, 0xb0000001, 0x400000, 0),
        ("user-board-ctrl", "LDW A,[B]", 0xffff0017, 11, 0x401000, 0x400000, 0),
        ("user-jalr-align", "JALR L,ZERO,3", 0x4013, 4, 3, 0x400000, 0),
        ("user-jalr-absent", "LI A,0x80000000\nJALR L,A,0", 0x4013, 7, 0x80000000, 0x80000000, 0x40000c),
        ("user-align-before-page", "STW A,[B+1]", 0, 6, 0x401001, 0x400000, 0),
    ]:
        yield Case(name, user_image(ins, pte=pte),
                   {"phase": 2, "epc": epc, "badaddr": bad, "cause": cause, "L": link})
    yield Case("user-execute-only-fetch", user_image("SYS", code_pte=0x3019),
               {"phase": 2, "cause": 1, "epc": 0x400004, "badaddr": 0})
    yield Case("user-wx-fetch-denied", user_image("SYS", code_pte=0x301f),
               {"phase": 2, "cause": 7, "epc": 0x400000, "badaddr": 0x400000, "tag": 0})
    for name, ins, pte, cause in [
        ("user-execute-only-read-denied", "LDW A,[B]", 0x4019, 8),
        ("user-reserved-pte-read-denied", "LDW A,[B]", 0x4033, 8),
        ("user-wx-store-denied", "STW A,[B]", 0x401f, 9),
        ("user-write-without-read-denied", "STW A,[B]", 0x4015, 9),
    ]:
        yield Case(name, user_image(ins, pte=pte),
                   {"phase": 2, "cause": cause, "epc": 0x400000, "badaddr": 0x401000, "A": 1},
                   witnesses=({"cause": cause, "epc": 0x400000, "badaddr": 0x401000, "tag": 0},))
    yield Case("user-rx-mmio-read-denied", user_image("LDW A,[B]", pte=0xffff201b,
        handler="LI I,0xffff2000\nLDW X,[I]\nHALT"),
        {"phase": 2, "cause": 11, "epc": 0x400000, "badaddr": 0x401000, "A": 1, "X": 42},
        events=((0, "rx", 42),),
        witnesses=({"cause": 11, "epc": 0x400000, "badaddr": 0x401000, "tag": 0},))
    yield Case("user-cas-mmio-no-read", user_image("CAS A,B,C", pte=0xffff2017,
        handler="LI I,0xffff2000\nLDW X,[I]\nHALT"),
        {"phase": 2, "cause": 12, "epc": 0x400000, "badaddr": 0x401000, "A": 1, "X": 1},
        events=((0, "rx", 1),),
        witnesses=(
            {"pc": 0x100, "cause": 12, "epc": 0x400000, "badaddr": 0x401000, "A": 1, "tag": 0},
            {"X": 1, "tag": 2, "pa": 0xffff2000, "width": 4, "value": 1},
        ))
    # Query the same UART FIFO after a U-mode bad width; failed MMIO cannot consume a byte.
    yield Case("user-uart-atomic", user_image("LDW Y,[B]\nLDBU Z,[B]", pte=0xffff2017,
        handler="LI I,0xffff2000\nLDW X,[I]\nHALT"),
        {"phase": 2, "cause": 11, "Y": 0x81, "X": 0x82, "Z": 0, "badaddr": 0x401000},
        events=((0, "rx", 0x81), (0, "rx", 0x82)))


def invoke(args):
    p = subprocess.run(args, capture_output=True, text=True, timeout=90)
    if p.returncode:
        raise ValueError(f"{args[0]} exited {p.returncode}: {p.stderr[:2000]}")
    return p.stdout


def trace(args):
    rows = []
    for n, line in enumerate(invoke(args).splitlines(), 1):
        tokens = line.split()
        if len(tokens) != len(FIELDS) or any(not t.isascii() or not t.isdecimal() for t in tokens):
            raise ValueError(f"invalid trace row {n}: {line[:180]}")
        row = tuple(map(int, tokens))
        if max(row) > MASK:
            raise ValueError(f"field wider than 32 bits in row {n}")
        rows.append(row)
    if not rows:
        raise ValueError("empty execution trace")
    return rows


def compare(reference, actual, implementation):
    if len(reference) != len(actual):
        raise ValueError(f"{implementation}: {len(actual)} steps, Lean: {len(reference)}")
    for n, (expected, seen) in enumerate(zip(reference, actual), 1):
        if expected != seen:
            diffs = [f"{k}: Lean={a:#x}, Rust={b:#x}"
                     for k,a,b in zip(FIELDS,expected,seen) if a != b]
            raise ValueError(f"{implementation} step {n}: {', '.join(diffs)}")


def matches(row, expected):
    return all(row[FIELDS.index(k)] == v for k, v in expected.items())


def check_case(case, rust, lean, directory):
    src, image = directory / "case.s", directory / "case.bin"
    src.write_text(case.source, encoding="utf-8")
    invoke([rust, "asm", src, image])
    words = [str(w) for (w,) in struct.iter_unpack("<I", image.read_bytes())]
    events = directory / "events"
    events.write_text("".join(f"{n} {k} {v}\n" for n,k,v in case.events))
    limit = 4096
    oracle = [lean, str(limit), *words, *(f"{n}:{k}:{v}" for n,k,v in case.events)]
    if case.sectors:
        oracle.append(f"disk:{case.sectors}:{'ro' if case.readonly else 'rw'}")
    reference = trace(oracle)
    if case.rows is not None and len(reference) != case.rows:
        raise ValueError(f"expected {case.rows} steps, got {len(reference)}")
    if not matches(reference[-1], case.final):
        seen = {k: reference[-1][FIELDS.index(k)] for k in case.final}
        raise ValueError(f"terminal state {seen} differs from {case.final}")
    records = iter(reference)
    for witness in case.witnesses:
        if not any(matches(row, witness) for row in records):
            raise ValueError(f"missing ordered witness {witness}")
    for flags in [[], ["--no-cache"]]:
        command = [rust, "trace", image, str(limit), "--events", events, *flags]
        if case.sectors:
            disk = directory / "disk"
            with disk.open("wb") as stream:
                stream.truncate(512 * case.sectors)
            command.extend(["--disk-ro" if case.readonly else "--disk", disk])
        compare(reference, trace(command), "Rust " + ("uncached" if flags else "cached"))
    return len(reference)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--rust", type=Path, help="override the Rust CLI binary")
    cli.add_argument("--lean", type=Path, help="override the Lean trace binary")
    cli.add_argument("--build", action="store_true", help="build the standard Rust and Lean binaries first")
    cli.add_argument("--case", action="append", default=[], metavar="NAME",
                     help="run a named scenario (repeatable, defaults to all)")
    args = cli.parse_args()
    if args.build and (args.rust is not None or args.lean is not None):
        cli.error("--build uses the standard binaries and cannot be combined with --rust or --lean")

    cases = list(suite())
    names = {case.name for case in cases}
    unknown = set(args.case) - names
    if unknown:
        cli.error("unknown scenario: " + ", ".join(sorted(unknown)))
    if args.case:
        selected = set(args.case)
        cases = [case for case in cases if case.name in selected]

    if args.build:
        try:
            subprocess.run(["cargo", "build", "--release", "--locked", "--bin", "dcpu32"],
                           cwd=ROOT, check=True)
            subprocess.run(["lake", "build"], cwd=ROOT/"verification", check=True)
        except (OSError, subprocess.SubprocessError) as e:
            sys.exit(f"prepare conformance binaries: {e}")

    rust = (args.rust or ROOT/"target/release/dcpu32").resolve()
    lean = (args.lean or ROOT/"verification/.lake/build/bin/trace").resolve()
    total = 0
    with tempfile.TemporaryDirectory(prefix="dcpu32-traces-") as tmp:
        for case in cases:
            try:
                steps = check_case(case, rust, lean, Path(tmp))
            except (OSError, ValueError, subprocess.SubprocessError) as e:
                sys.exit(f"{case.name}: {e}")
            print(f"{case.name}: {steps} steps")
            total += steps
    print(f"{len(cases)} images, {total} architectural steps matched Lean in both Rust modes")


if __name__ == "__main__":
    main()
