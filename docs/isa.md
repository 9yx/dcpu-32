English · [Русский](isa.ru.md) · [简体中文](isa.zh-Hans.md) · [日本語](isa.ja.md)

# DCPU-32 ISA 1.0-draft

<a id="1-машина-и-состояние-сброса"></a>

## 1. Machine and reset state

Profile v1 specifies one core, two modes (U — application, K — kernel), 32-bit virtual and physical **byte** addresses and little-endian byte order. A byte corresponds to 8 bits. The total size of the virtual address space of one process is 4 GiB. Each instruction occupies four bytes and starts at an address that is a multiple of four. Data and executable code may reside in the same physical RAM.

| Register code | Name | Semantics |
|---|---|---|
| 0…7 | A, B, C, X, Y, Z, I, J | Full 32-bit registers |
| 8…11 | R8, R9, R10, EX | Full 32-bit registers. EX can hold the high part of a result by explicit assignment |
| 12 | ZERO | Reads yield 0, writes discard the result. Memory accesses, faults and the remaining effects of the instruction are preserved |
| 13 | TP | Thread-local data pointer per the ABI |
| 14 | L | Return address per the ABI |
| 15 | SP | In U denotes USP, in K denotes KSP. The two cells are independent |

PC contains the address of the current instruction. For each instruction, the source registers are read before any write to the result. The designations r0…r15 and the names from the table encode the same registers. There is no shared arithmetic flags register. Comparisons and carry are expressed as explicit results. Code that uses EX as a temporary register preserves it according to the ABI.

After a hardware reset, PC=0, mode K, IRQ enable is cleared, state Running, all mutable registers, including both SPs, are zero. The initial contents of RAM and devices are set by the [board](platform.md). Arithmetic on registers and addresses is performed modulo M=2³², unless the computation of a wide intermediate result is specified separately. Signed values use two's complement.

<a id="2-машинный-код"></a>

## 2. Machine code

Bit 0 is the least significant. The following table divides the *numeric value* of the word into fields. In the file, the least significant byte of this word is located first. All opcode numbers below are hexadecimal.

| Format | 31…26 | 25…22 | 21…18 | 17…14 | Remainder |
|---|---|---|---|---|---|
| R | op | d | a | b | 13…0 = 0 |
| I | op | d | a | part of imm18 | 17…0 = imm18 in full |
| U | op | d | part of imm22 | part of imm22 | 21…0 = imm22 in full |
| J | op | part of imm26 | part of imm26 | part of imm26 | 25…0 = imm26 in full |
| Z | op | 0 | 0 | 0 | 13…0 = 0 |

In format I, the write of the destination operand or of the first source is determined by the specific instruction. For decoder checking: `wordR=(op<<26)|(d<<22)|(a<<18)|(b<<14)`, `wordI=(op<<26)|(d<<22)|(a<<18)|(imm & 0x3ffff)`. A nonzero reserved field and any unallocated op cause Illegal. Extending the instruction set requires a new profile. Instructions have no additional words, no branch shadow slot and no mandatory pair.

<a id="3-непривилегированные-команды"></a>

## 3. Unprivileged instructions

In the tables `x=R[a]`, `y=R[b]`, `v=R[d]`, `n=PC+4`. The notation `s(x)` gives the signed value, `sx(i)` sign-extends the field to 32 bits, `lo` takes the remainder modulo M, `hi(t)=lo(floor(t/M))`. The binary result is written to d. The normal next PC is n. In R-forms, each source register may coincide with the destination.

| op | Form and mnemonic | Result |
|---|---|---|
| 00 | Z NOP | Complete the step |
| 01 | R ADD d,a,b | lo(x+y) |
| 02 | R SUB d,a,b | lo(x−y) |
| 03 | R MUL d,a,b | lo(x·y) |
| 04 | R MULHU d,a,b | hi(x·y) |
| 05 | R MULHS d,a,b | hi(s(x)·s(y)) |
| 06 | R DIVU d,a,b | Integer part of x/y |
| 07 | R DIVS d,a,b | lo(s(x)/s(y)) with truncation toward zero |
| 08 | R REMU d,a,b | Remainder of unsigned division |
| 09 | R REMS d,a,b | lo(s(x)−q·s(y)), where q is the mathematical signed quotient with truncation toward zero |
| 0A | R AND d,a,b | Bitwise AND |
| 0B | R BOR d,a,b | Bitwise OR |
| 0C | R XOR d,a,b | Bitwise exclusive OR |
| 0D | R SHL d,a,b | lo(x·2ᵏ) |
| 0E | R SHR d,a,b | floor(x/2ᵏ) |
| 0F | R ASR d,a,b | lo(floor(s(x)/2ᵏ)) |
| 10 | R SLTU d,a,b | 1 if x<y, otherwise 0 |
| 11 | R SLTS d,a,b | 1 if s(x)<s(y), otherwise 0 |
| 12 | I ADDI d,a,i | lo(x+sx(i)) |
| 13 | I ANDI d,a,i | x AND i, i zero-extended |
| 14 | I ORI d,a,i | x OR i, i zero-extended |
| 15 | I XORI d,a,i | x XOR i, i zero-extended |
| 16 | U LUI d,i | lo(i·1024) |
| 17 | U AUIPC d,i | lo(PC+i·1024), base is the address of the instruction itself |

For shifts, k=y AND 31. With a zero divisor, DIVU and DIVS yield 0xffffffff, REMU and REMS return x. When dividing −2³¹ by −1, the DIVS result is 0x80000000, REMS is zero. Division instructions do not raise an arithmetic exception. For multiword addition, the carry can be obtained with the SLTU instruction on the sum and one of the addends.

| op | Format I, syntax | Action by EA=lo(x+sx(i)) |
|---|---|---|
| 18 | LDBU d,[a+i] | Byte with zero extension |
| 19 | LDBS d,[a+i] | Byte with sign extension |
| 1A | LDHU d,[a+i] | 16 bits with zero extension |
| 1B | LDHS d,[a+i] | 16 bits with sign extension |
| 1C | LDW d,[a+i] | 32 bits |
| 1D | STB d,[a+i] | Write the low 8 bits of v |
| 1E | STH d,[a+i] | Write the low 16 bits of v |
| 1F | STW d,[a+i] | Write v |

The address must be a multiple of the operation width in bytes. On violation, Align occurs before accessing the MMU or a device. A naturally aligned operation does not cross a page boundary. The memory of one core is sequentially consistent. An MMIO access may have a side effect and is always performed exactly once upon successful completion of the instruction.

| op | Instruction | Semantics |
|---|---|---|
| 20 | I BEQ d,a,k | Branch if v=x |
| 21 | I BNE d,a,k | Branch if v≠x |
| 22 | I BLTU d,a,k | Branch if v<x |
| 23 | I BGEU d,a,k | Branch if v≥x |
| 24 | I BLTS d,a,k | Branch if s(v)<s(x) |
| 25 | I BGES d,a,k | Branch if s(v)≥s(x) |
| 26 | J JMP k | Unconditional direct branch |
| 27 | J CALL k | L=n, direct branch |
| 28 | I JALR d,a,i | Target lo(x+sx(i)) in bytes. Check the multiple of 4, then R[d]=n and PC=target |
| 29 | R CAS d,a,b | A single atomic access to a RAM word at address x. Read old. If old=v, write y, then always R[d]=old |
| 2A | Z FENCE | All preceding data and MMIO operations are complete before subsequent ones |
| 2B | Z FENCEI | Subsequent fetches see preceding writes to code, including through another virtual address |
| 2C | Z SYS | In U, synchronous entry into K with PC=n saved. In K causes Illegal |

The target of a relative branch is lo(n+4·sx(k)) with the width k of the corresponding format. For a not-taken branch, PC=n. For JALR, an alignment fault preserves the previous link register. The availability of the target page is checked at the **next fetch**. A successfully executed CALL or JALR to a missing page has already written the return address. CAS requires read and write permissions even when the compared words do not match. For MMIO, CAS causes Access before reading the device. All memory operations, including CAS, are atomic with respect to IRQ delivery on one core.

Pseudo-instructions occupy exactly one instruction: `SET d,a` = `BOR d,a,ZERO`, `RET` = `JALR ZERO,L,0`, `JSR label` = `CALL label`. The full constant c is loaded using `LUI d,c>>10` and `ORI d,d,c&1023`. The performance of assembler pseudo-instructions is evaluated by the instructions actually generated.

<a id="4-системные-команды-и-регистры"></a>

## 4. System instructions and registers

The instructions below execute only in K. An attempt from U causes Privileged, before reading a CSR or changing state. Mode U always allows preemption by a hardware IRQ.

| op | Instruction | Semantics |
|---|---|---|
| 2D | I CSRR d,csr | a=0. R[d] receives the value of the system register at the unsigned imm18 |
| 2E | I CSRW csr,d | a=0. Write v to the CSR at the unsigned imm18 |
| 2F | Z ERET | Resume execution from EPC in the mode from ESTATUS, select the corresponding SP and restore IE. For U set IE=1 |
| 30 | Z TLBI | Synchronously invalidate cached walk results of all levels, permissions and negative responses of the current ASID for fetch and data |
| 31 | Z WFI | Complete the instruction with PC=n. Wait for a nonzero IP, wakeup is possible with IE=0 |
| 32 | Z HALT | Complete the instruction with PC=n, transition to Halted until reset |

On ERET, the multiple-of-four alignment of EPC is checked before changing mode. This is the permitted way to first enter U when loading an application. WFI with an already nonzero IP leaves the core Running. For a sleeping core, an input signal with IP≠0 transitions it to Running. At the next boundary, the normal IRQ entry rules apply. Halted and Fatal preserve the CPU state until reset.

| Number | CSR | Read and write |
|---|---|---|
| 00 | STATUS | Bit 0 = IE. Bit 1 when read equals 1 in K. On write only bits 0 and 1 are allowed, bit 1 is ignored |
| 01 | TVEC | Physical byte address of the single entry point, a multiple of 4 |
| 02 | EPC | Full 32-bit return address value |
| 03 | ESTATUS | Bits 0 and 1 hold the previous IE and mode (K=1). The core can set the state for ERET |
| 04 | CAUSE | Read-only, code of the last entry or fatal error |
| 05 | BADADDR | Read-only, clarification of the cause per the table below |
| 06 | PTBR | Physical address of the root table of the current user, a multiple of 4096 |
| 07 | ASID | Bits 15…0 set the address space identifier |
| 08 | USP | The user SP in full, accessible in K even when the user stack is inaccessible |
| 09 | IP | Read-only, active hardware requests after the board mask |
| 0A | KSP | The current banked kernel SP. A write is visible through r15 in K |

An unallocated CSR, a write to a read-only register, misalignment of TVEC/PTBR and ones in undescribed bits of writable CSRs cause Illegal. A write to PTBR checks alignment. The availability check of the root page is performed during translation. CAUSE and BADADDR are reset to 0. Saving the full thread in memory (GPR, USP, EPC, ESTATUS and the address space context) is performed by the microkernel. Hardware entry does not access user memory.

<a id="5-изоляция-и-перевод-адресов"></a>

## 5. Isolation and address translation

K uses physical addresses for code and data. In U, every access, including instruction fetch, undergoes translation. The page size is 4096 bytes. The VA bits are divided into the directory index [31:22], the table index [21:12] and the offset [11:0]. The tables are located entirely on aligned pages of physical RAM. The walk consists only of reads of 32-bit little-endian words. The device never receives a request from the walk mechanism.

1. Read the PDE at `PTBR + 4*directoryIndex`. Bit 0 must equal 1, bits 11…1 must be zero. The high 20 bits set the address of the second table in units of pages.
2. Read the PTE at `(PDE & 0xfffff000) + 4*tableIndex`. Bits 31…12 set the physical page number. Bits 0…4 respectively V (present), R, W, X and U. Bits 11…5 are reserved for zeros.
3. U requires V=U=1 and permission for the operation. Fetch requires X, load requires R, store requires W, CAS requires both R and W. W requires R. Write checking does not depend on the actual change of data bits. Combining W and X in one PTE is not allowed. X without R allows the page for execution only.
4. Obtain the PA by concatenating the physical page number and the VA offset. Apply the board's physical rules. For MMIO, require X=0 even for data access and explicit board permission for U mode. For fetch, require RAM. PTE permission by itself does not open the board's control registers.

An inaccessible page table page, a missing entry, a reserved bit, an invalid combination of attributes, or insufficient permission yield PageFetch, PageRead, or PageWrite. For CAS, PageWrite is used. A valid translation hitting a physical hole, MMIO with X=1, a forbidden port, or an unsupported width yields the corresponding Access. There are no hardware accessed/dirty writes in the PTE. The OS can track the first write by protecting the page. A fault before commit guarantees the possibility of copy-on-write for ordinary user STW and CAS.

ASID is intended to preserve translations when switching processes. When returning to an unchanged pair (ASID, PTBR), no flush is needed. Before the next entry into U, the kernel **must perform a TLBI** for each affected ASID after modifying its tables, revoking permissions, reassigning the ASID, or replacing its root. For a shared table, the flush is needed for all ASIDs that used it; a deferred flush is permissible until each of them is next run. For a new ASID not yet used since reset, the cache is empty. Writing the ASID or PTBR is not itself considered an invalidation. Until the mandatory TLBI, the implementation may use the previous translation of that ASID. After the TLBI, all subsequent accesses use the new walk result. This also applies to the cache of decoded user code.

The kernel keeps the pages of the tables themselves and kernel memory outside mappings writable by unprivileged processes. Giving one physical frame to two processes allows them to exchange data within the granted permissions. Different ASIDs with the same VA share nothing automatically. Frame allocation, COW copying, and issuing process descriptors remain microkernel policy.

After loading or modifying machine code in RAM, the software performs FENCEI before transferring control to the modified region. Before this boundary, a fetch of the modified aligned word may see the old or the new full word. After the boundary, all previous writes to RAM by this core are visible to fetches through any alias. FENCEI and TLBI solve different problems. When replacing a mapping while simultaneously writing new code, both operations are needed. A cold load of the image precedes the first fetch and establishes a consistent initial state.

<a id="6-точный-шаг-и-вход-в-ядро"></a>

## 6. Exact step and entry into the kernel

External board events are applied between steps in the order in which the platform delivered them. At the Running boundary with IE=1 and IP≠0, **instead of executing the next instruction**, one entry via IRQ is performed. Otherwise the CPU checks PC alignment, translation, and fetch accessibility, decodes the word, checks the validity of the form, privilege, data alignment, page permissions, and physical access — in exactly that order, skipping inapplicable checks. Reading a CSR with an invalid number in K is an Illegal execution error. The checks are completed before writing the link register, destination, RAM, or device effect. After a successful instruction, all its effects are committed, including the new PC. An interrupt has no delivery point inside CAS or in the middle of an MMIO operation.

| CAUSE | Event | EPC and BADADDR |
|---|---|---|
| 01 | SYS from U | EPC=n, BADADDR=0 |
| 02 | Illegal, including invalid form | EPC=PC of the instruction, BADADDR=full word |
| 03 | Privileged | EPC=PC of the instruction, BADADDR=full word |
| 04 | AlignFetch, including an invalid JALR/ERET target | EPC=current PC, BADADDR=unaligned fetch address or target |
| 05, 06 | AlignRead, AlignWrite | EPC=PC of the instruction, BADADDR=effective address, for CAS code 06 |
| 07, 08, 09 | PageFetch, PageRead, PageWrite | EPC=current PC, BADADDR=access VA |
| 0A, 0B, 0C | AccessFetch, AccessRead, AccessWrite | EPC=current PC, BADADDR=access address before translation, for CAS code 0C |
| 80000000 | Board IRQ, sources listed by IP | EPC=current PC before fetch, BADADDR=0 |

CAUSE values are given in hex. Entry from U or via an allowed IRQ from K atomically writes EPC, ESTATUS, CAUSE, BADADDR, sets K and IE=0, and assigns PC=TVEC. TVEC is physical. GPR, USP, KSP, PTBR, and ASID are preserved; the CPU does not write memory on entry. In particular, the value of R15 on entry to the handler is already read from KSP. A successful SYS is considered completed. An interrupt and a synchronous error do not complete the instruction. On PageFault, the handler can fix the mapping, perform a TLBI, and ERET with the original EPC. For SYS, EPC already points to the continuation.

A synchronous error during execution **in K**, including when fetching the handler's first instruction from inaccessible RAM, puts the kernel into Fatal. It writes CAUSE, BADADDR, EPC, ESTATUS according to the table's rules, clears IE, leaves PC at the faulting instruction, and stops fetching. There is no recursive entry to the same TVEC. A handler intending to allow nested IRQs first saves EPC and ESTATUS in a kernel frame, and if necessary also CAUSE and BADADDR. A repeated IRQ will overwrite the hardware context. The kernel acknowledges the source on the board before enabling IE, otherwise the request may repeat. The kernel checks a bad user pointer and translates it in software before physical access on its own behalf.

<a id="7-граница-версии"></a>

## 7. Version boundary

V1 is designed for a uniprocessor system with an MMU, timer, console, and block device. Threads of one kernel can use CAS for synchronization. Floating point is implemented in software according to the ABI. SMP, DMA, and multi-core coherence profiles will require a separate specification. The OS kernel chooses the scheduling and IPC policy, while process, file, and name services can live in U. The mandatory CPU result for a program is determined by the given rules and the ordered stream of external events.

A historical reference for register names is [DCPU-16 v1.7](https://gist.github.com/metaphox/3888117). The address space mechanism takes into account the experience of explicit MMU synchronization when reusing ASIDs, described in [RISC-V Privileged Architecture](https://docs.riscv.org/reference/isa/priv/supervisor.html). The instruction formats, CSR numbers, and entry rules above belong to DCPU-32.
