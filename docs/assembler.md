English · [Русский](assembler.ru.md) · [简体中文](assembler.zh-Hans.md) · [日本語](assembler.ja.md)

<a id="ассемблер-dcpu-32"></a>

# DCPU-32 assembler

The assembler accepts UTF-8 and returns a flat image with a base byte address of 0. In Rust, the entry point is `dcpu32::assembler::assemble(&str) -> Result<Vec<u8>, String>`. On error, a message with the line number is returned. For the application segment, `assemble_at(source, base)` assigns the given virtual address to the first byte. Labels and `.org` use absolute addresses; the result size includes only bytes starting from base. For example, `.word here` at label `here` at the start of a segment with base `0x00400000` writes `00 00 40 00`. The image may end immediately after byte `0xffffffff`; the next label or byte would go beyond the address space. Machine words are written in little-endian. The encoding, field roles and operand order of each machine instruction are given in the [ISA specification](isa.md).

<a id="запись-программы"></a>

## Writing a program

A line allows labels of the form `name:`, followed by one instruction or directive. A label denotes the byte address of the next element. The first character of a name is a Latin letter or underscore; the remaining characters may also be digits. Labels are case-sensitive and allow forward references. Instruction, register, CSR and directive names are case-insensitive. A comment starts with `;` or `#` and continues to the end of the line. Operands are separated by commas.

```asm
        LA   I, message
        LDBU A, [I]
        JSR  twice
        HALT

twice:  ADD  A, A, A
        RET
message: .byte 21
```

The names of `A, B, C, X, Y, Z, I, J, R8, R9, R10, EX, ZERO, TP, L, SP` match `r0…r15` in order. CSRs accept names from the ISA or a numeric 18-bit unsigned index. For example, `CSRW TVEC,A` and `CSRR B,0x01`. Unallocated numeric indices are encoded for programs that check the Illegal exception.

Decimal integers are written as `17`, hexadecimal as `0xff`, binary as `0b101`. A leading sign is allowed. For loads and stores, the address is written as `[SP]`, `[SP + 8]` or `[SP - 4]`. The offset is measured in bytes and occupies signed 18 bits. In conditional branches, JMP and CALL, **a label denotes the target**, and **a number denotes a signed offset in instructions from the next PC**. For example, `JMP -1` loops the current instruction. JALR uses a byte offset from the base register.

Immediate fields are checked according to the ISA rules. ADDI and JALR accept −131072…131071, ANDI/ORI/XORI accept 0…262143, LUI and AUIPC — 0…4194303. To construct an absolute constant or load a label address, `LI` and `LA` are fully suitable. In the operands of `LI`, `LA`, relative branches, `.word` and `.byte`, addresses of the form `метка + число` and `метка - число` are allowed. The number specifies a byte offset from 0 to 0xffffffff; the address is computed modulo 2³². For example, `LA B,table+4` loads the address of the second 32-bit element, and `JMP loop+4` jumps to the instruction after label `loop`. For `.byte`, the resulting address must fit in a byte.

| Pseudo-instruction | Expansion |
|---|---|
| `SET d,a` | `BOR d,a,ZERO` |
| `RET` | `JALR ZERO,L,0` |
| `JSR target` | `CALL target` |
| `LI d,c` or `LA d,c` | `LUI d,c>>10`, then `ORI d,d,c&1023`. Occupies 8 bytes for any value of c |

<a id="данные-и-размещение"></a>

## Data and placement

| Directive | Action |
|---|---|
| `.byte v, …` | Write one byte per value in the range −128…255 |
| `.word v, …` | Write four little-endian bytes per value in the range −2³¹…2³²−1 |
| `.space n` | Add n zero bytes |
| `.align n` | Pad with zeros to an address that is a multiple of n bytes. n is a positive power of two |
| `.org n` | Pad with zeros to the absolute byte address n; moving backwards is an error |

In data, instead of a number, you can write a label address that fits in the corresponding field. Placement parameters are numeric constants. Data words allow dense packing, but LDW reads and the address of each instruction require alignment to 4. Before code, after byte data, you can place `.align 4`. The image size is limited by the board's maximum physical RAM (1 GiB). The loader checks the capacity of the selected configuration.
