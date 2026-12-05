English · [Русский](conformance.ru.md) · [简体中文](conformance.zh-Hans.md) · [日本語](conformance.ja.md)

<a id="dcpu-32-v1--контрольные-примеры-и-план-верификации"></a>

# DCPU-32 v1 • Test vectors and verification plan

The given inputs and expected results are part of the 1.0-draft project contract. They apply to the emulator, the Lean model and other implementations. The full definition of instructions and exceptions is given in the [ISA](isa.md), of devices — in the [board specification](platform.md), of calling conventions — in the [ABI](abi.md).

<a id="1-машинные-образы"></a>

## 1. Machine images

On the left is the byte PC in hex, in the center is the numeric value of a 32-bit word in hex. In the image, a word is written as four bytes, least significant first. For example, the first word of the program 1 in the file has the form `ff ff 33 48`. Each program starts from a cold reset of K; all mutable registers and the rest of RAM are zeroed.

<a id="11-перенос-как-явный-результат"></a>

### 1.1. Carry as an explicit result

```text
00  4833ffff  ADDI A,ZERO,-1
04  48700001  ADDI B,ZERO,1
08  04804000  ADD  C,A,B
0c  40c84000  SLTU X,C,B
10  c8000000  HALT
```

After five steps, PC=0x14, A=0xffffffff, B=1, C=0, X=1 and the CPU is in Halted. The fifth step completes HALT. In K of the next transition, no jump to the IRQ handler occurs from this state.

<a id="12-байтовый-указатель-и-ветвление"></a>

### 1.2. Byte pointer and branching

```text
00  49300200  ADDI Y,ZERO,0x200
04  4833ffff  ADDI A,ZERO,-1
08  74100001  STB  A,[Y+1]
0c  64900001  LDBS C,[Y+1]
10  60d00001  LDBU X,[Y+1]
14  80800001  BEQ  C,A,+1
18  48700011  ADDI B,ZERO,17
1c  c8000000  HALT
```

Seven instructions have completed. The PC sequence after each is 4, 8, 12, 16, 20, 28, 32 in decimal. Exactly one byte of RAM[0x201]=0xff was changed. The word RAM[0x200]=0x0000ff00. C=0xffffffff, X=255, B=0. The branch offset is measured from the next PC in instructions; the STB offset is measured from the base register in bytes.

<a id="13-вызов-и-возврат"></a>

### 1.3. Call and return

```text
00  9c000001  CALL +1
04  c8000000  HALT
08  48700011  ADDI B,ZERO,17
0c  a3380000  JALR ZERO,L,0
```

The PC sequence after the steps is 8, 12, 4, 8. At the last step the CPU is in Halted, L=4, B=17, SP=0. Calling a leaf function proceeds without reading or writing the stack. Additional overlap check: with PC=0x40 and L=0x100, the instruction `JALR L,L,0` transfers control to 0x100 and writes the value 0x44 to L.

<a id="2-вход-в-ядро-права-и-атомарность"></a>

## 2. Kernel entry, permissions and atomicity

Here the initial architectural state of each experiment is set. The initial state can be recorded via the test bench or boot code in K. Each experiment is independent. Unless otherwise specified, all registers not modified by this transition are checked, as well as the absence of extraneous writes.

**General configuration.** 64 MiB RAM, TVEC=0x100, KSP=0x9000, USP=0xfffffff1, ASID=7, PTBR=0x1000. The table words below are written to physical memory in little-endian. All other entries are zero. The handler code resides in physical RAM. Before starting the edited space, the CPU executes TLBI and FENCEI in K. The process starts with VA=0x00400000 in U, IE=1, and no board requests.

| PA of entry | Value | Purpose |
|---|---|---|
| 0x1004 | 0x00002001 | Directory index 1 points to the table at 0x2000 |
| 0x2000 | 0x0000301b | VA 0x00400000 → PA 0x3000, RX and U |
| 0x2004 | 0x00004013 | VA 0x00401000 → PA 0x4000, R and U |

1. **System call with an unusable stack.** At PA=0x3000 lies `b0000000` (SYS), at PA=0x100 — `bc000000` (ERET). After SYS, mode K, PC=0x100, active SP=0x9000, USP=0xfffffff1, EPC=0x00400004, ESTATUS=1, CAUSE=1, IE=0. There are no accesses to stack memory. After ERET, mode U, PC=0x00400004, SP=0xfffffff1, IE=1. Tables and data are preserved.
2. **Fault with retry.** At PA=0x3000 lies `7c040000` (STW A,[B+0]), A=0xfeedface, B=0x00401000. The first attempt enters K with CAUSE=9, BADADDR=0x00401000, EPC=0x00400000. The initial word at PA=0x4000 remains zero. The kernel copies the original page into frame 0x5000, writes PTE=0x5017 at PA=0x2004, performs TLBI and ERET. The repeated STW writes 0xfeedface at PA=0x5000, does not modify 0x4000, and continues from PC=0x00400004.
3. **Isolation and ASID reuse.** In the first space, reading VA=0x00401000 returns the word 0x11111111 from frame 0x4000. With a different root and ASID=8, the same address is mapped readable to frame 0x6000 with the word 0x22222222. After switching, the second read must return 0x22222222. Now the kernel reuses ASID=7, sets the root of the second space for it, and performs TLBI. Another read returns 0x22222222 even with caches enabled. After clearing V and TLBI, the same read yields PageRead.
4. **CAS before the match check.** At PA=0x3000 lies `a4048000` (CAS A,B,C), B=0x00401000, A=1, C=2, the target word equals 0. With the original R mapping, the result is PageWrite, A=1, memory intact. On the RW mapping (PTE=0x4017, then TLBI), the retry gives A=0, memory equals 0. The next CAS with A=0 and the same B,C leaves A=0, writes 2. Both successful outcomes complete in one instruction each.
5. **Privilege boundary.** In U, a correctly encoded CSRR A,IP (`b4000009`) yields Privileged with BADADDR=0xb4000009, EPC=0x00400000. The word `b0000001` (nonzero SYS reserved field) yields Illegal before entering via SYS. When VA=0x00401000 is mapped to the IRQ controller with PTE=0xffff0017, a normal LDW read yields AccessRead, BADADDR contains the VA. With the same mapping to the UART (PTE=0xffff2017), a valid LDW of RX_DATA extracts one byte, while an LDBU of the same port yields AccessRead and preserves the FIFO.
6. **Exception ordering.** In U, the instruction `a3800000` (JALR L,A,0) with A=3 yields AlignFetch, BADADDR=3, EPC points to the JALR, L is preserved. With A=0x80000000 and a missing target page, JALR completes the write L=0x00400004. As a separate next step, PageFetch occurs with EPC=BADADDR=0x80000000. For an STW to a missing page at an odd address, AlignWrite occurs before the table walk.
7. **Hardware preemption.** The timer bit IRQ_MASK is enabled. Before the user instruction, supply a TICK that exhausts the armed delay. The step enters K with CAUSE=0x80000000, EPC=0x00400000 and IP=1. After acknowledging the timer, IP=0. ERET resumes the same user instruction. In the same experiment with IE=0 in K, a nonzero IP wakes WFI and allows the kernel to poll the board without entering via IRQ.
8. **First fault in the handler.** Set TVEC to an aligned physical address in a memory hole. SYS successfully switches the mode. The next fetch from K yields Fatal with AccessFetch, EPC=BADADDR=TVEC. There is no re-entry via TVEC and no write to the user stack.

<a id="3-контракты-для-реализации-и-lean"></a>

## 3. Contracts for the implementation and Lean

The hexagonal Rust implementation must allow a CPU step, reset, and an external event to be supplied through input ports. For the test bench, the architectural state and a log of completed MMIO transactions are available. The CPU determines the order of checks and the commit of the step. RAM and the board service physical requests through the output port; image loaders, disk storage, the terminal, and the clock form adapters. In the hot loop, static dispatch of the port, direct access to the RAM page after checking, and caching of decoding are permissible. The profile does not require memory allocation, a host system call, or a virtual call for each instruction.

During the development of the formal model, a transition is described as a function of the state and input events. For unsynchronized modification of code or translations, the ISA permits several outcomes. Comparison of deterministic traces is performed for programs that have executed the prescribed FENCEI and TLBI. The verification plan separates three results:

| Level | What must be established |
|---|---|
| Lean theorems | Reversibility of encode/decode for admissible fields. Immutability of ZERO. A successful U access has an allowed translation and a physical operation. A synchronous U fault preserves user data, GPRs, both SP cells, and device state. SYS/ERET with a preserved context resumes execution from PC+4 |
| Properties with preconditions | Isolation for non-overlapping issued frames with protected tables and a completed TLBI. Assumptions about kernel correctness, the device map, the event sequence, and shared memory must be present in the formulations |
| Correspondence with Rust | On the same machine images and a single event stream, compare each architectural step, the stop reason, memory writes, trap registers, and device operations. Repeat with caches enabled. Trace agreement is experimental evidence. A universal theorem about Rust will require a formal connection between the executed Rust and the model |

The implemented theorems and their applicability conditions are described in the [Lean guide](../verification/README.md); the methodology and measurement results are in the [bench report](performance.md).
