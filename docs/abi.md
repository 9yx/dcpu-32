English · [Русский](abi.ru.md) · [简体中文](abi.zh-Hans.md) · [日本語](abi.ja.md)

<a id="dcpu-32-v1-программный-двоичный-интерфейс"></a>

# DCPU-32 v1. Software binary interface

Sections 1–6 define the profile for independent implementations of the C compiler, static loader and microkernel. Section 7 describes compatibility verification. Section 8 defines the methodology for future emulator measurements.

<a id="1-представление-объектов-c"></a>

## 1. Representation of C objects

The unit of addressing is the octet, `CHAR_BIT=8`. Numbers occupy consecutive bytes from least significant to most significant. Signed integers are represented in two's complement. The table gives `sizeof` and `_Alignof` in bytes.

| Type | Size | Alignment | Representation |
|---|---:|---:|---|
| `_Bool`, `char`, `signed char`, `unsigned char` | 1 | 1 | `_Bool` takes 0 or 1. Plain `char` signed |
| `short`, `unsigned short` | 2 | 2 | 16 bits |
| `int`, `long` and their unsigned variants | 4 | 4 | 32 bits, ILP32 |
| `long long`, `unsigned long long` | 8 | 8 | 64 bits |
| Pointer to object or function | 4 | 4 | Virtual byte address. The null pointer has all bits 0 |
| `float` | 4 | 4 | IEEE 754 binary32 |
| `double`, `long double` | 8 | 8 | IEEE 754 binary64 |
| `enum` | 4 | 4 | Representation of `int`. Public v1 enumerators fit in `int` |

`size_t` and `uintptr_t` are `unsigned int`, `ptrdiff_t`, `intptr_t` and `wchar_t` are `int`. The alignment of `max_align_t` is 8. The ABI uses a software implementation of floating-point operations. Arguments and results pass the bits of the number, including the sign of zero. Loading a function pointer and a direct call use the same code address, a multiple of 4.

In a structure, each ordinary field begins at the nearest free address that is a multiple of its alignment. In a union, all fields begin at offset 0. The alignment of an aggregate equals the maximum alignment of its fields, and the total size is rounded up to that alignment. In an array, the stride equals the total size of the element. Padding bytes have undefined contents.

For a bit-field, the storage unit has the size and alignment of the declared integer type. The unit begins at the nearest suitable free address and is reserved in full. Adjacent bit-fields of the same unit size share it sequentially from the least significant bit to the most significant. When the size changes, bits run out, or an ordinary field follows, the current unit is closed. An unnamed field of width 0 closes the unit and rounds the next position up to the alignment of its type. A field's width cannot exceed the width of the type. In a union, each bit-field starts its own unit at offset zero. Compiler extensions for packed and over-aligned types require a separate inter-module agreement.

<a id="2-регистры-и-кадр-обычного-вызова"></a>

## 2. Registers and the ordinary call frame

| Registers | Role | Obligation on return to the caller |
|---|---|---|
| r0–r3 = A, B, C, X | First four argument slots. A, B also serve for the result | The caller preserves the values it needs |
| r4–r5 = Y, Z and r11 = EX | Temporaries | The caller preserves the values it needs |
| r6–r10 = I, J, R8, R9, R10 | Local values | The callee restores the exact input values |
| r12 = ZERO | Constant zero | Reading yields 0 |
| r13 = TP | Thread pointer | Ordinary code preserves the value set by the environment |
| r14 = L | Return address | The callee preserves the address before a nested call if it will be needed for return |
| r15 = SP | Stack pointer of the current mode | Equal to the input SP before return |

The stack grows toward lower byte addresses. SP is a multiple of 16 on entry and at every call boundary. The frame is allocated by decreasing SP before writing data. The space below the current SP belongs to future frames or the handler. There is no hidden reserve below SP. A separate frame pointer is optional. If the compiler chooses I for this purpose, the general rule for preserving I applies.

A direct call executes `CALL`, an indirect call executes `JALR L, r, 0`. On entry, L contains the continuation address. Return `RET` means `JALR ZERO, L, 0`. If necessary, the prologue saves L and allocates space for local variables. The convention does not require a fixed offset for them.

<a id="3-аргументы-результат-и-переменное-число-параметров"></a>

## 3. Arguments, result and variable number of parameters

Arguments are laid out left to right over a logical array of slots of size 4 bytes. The number of the first slot is 0. The address of slot `i` equals `entry_SP + 4*i`. The caller allocates at least 16 bytes for the table and rounds the total size up to a multiple of 16. Slots 0–3 are passed **in A, B, C, X**. Their places in memory are reserved and may contain arbitrary bits. Slots starting from 4 are written to memory by the caller before the call. The area belongs to the active call. After return, the caller frees it.

- An integer smaller than a word is sign- or zero-extended according to the parameter type to 32 bits. `_Bool` is zero-extended. A one-word scalar occupies the next slot.
- A 64-bit scalar starts at an even slot number. The alignment hole is skipped. The first slot contains the low 32 bits, the second the high ones. Therefore such a pair always lies entirely in registers or entirely in memory.
- A parameter of structure or union type of any size is passed indirectly. The caller makes a separate, properly aligned copy of the full object and passes its address in one slot. The callee may modify the copy. It lives until return, and modifications through it do not change the caller's original object.
- An ordinary result of up to a word in size is returned in A according to the argument extension rules. For a scalar of 64 bits, A contains the low word and B the high word. For a result of structure or union type, the caller allocates an aligned result area. Its address occupies the **first hidden slot** before the ordinary arguments. The callee writes the object and returns the same address in A. For a `void` value, A and B after the call are arbitrary.
- In the public v1 profile, C names are exported without a prefix and without type decoration, case-sensitively. The profile describes the listed scalars, structures and unions. Extension types, register vectors and C++ exceptions require an additional ABI.

For an argument of `...`, the standard C promotions are applied first (`float` to `double`, integers of rank lower than `int` to `int` when the value is representable). Then the ordinary slot rules apply, including passing a copy of an aggregate. A variadic function that needs `va_list` saves the input A, B, C, X in their four reserved slots **before** using these registers for temporary values. This makes the argument table contiguous. `va_list` is a single byte pointer to the next slot. `va_start` skips the hidden result address and all named parameters together with their holes. `va_arg` aligns the cursor to the passed representation, reads the value and advances it by 4 or 8 bytes. For an aggregate, it reads the address of the copy and obtains the value by address. `va_copy` copies the cursor.

Example for `f(int x, long long y, int z)` with input SP = `0x1000`. The value `x` arrives in A. B is skipped. For `y = 0x1122334455667788`, C contains `0x55667788`, X contains `0x11223344`. The value `z` lies at address `0x1010`. The caller reserves 32 bytes. For `struct Pair g(int x)`, the result address arrives in A, `x` in B, and on return A again contains the result address.

<a id="4-вход-в-микроядро-и-переключение-потоков"></a>

## 4. Entry into the microkernel and thread switching

The user instruction `SYS` has no operands. On entry, EX contains the service number, A — an opaque endpoint identifier, B, C, X, Y — four 32-bit message words in that order. On the mode switch, the kernel banked SP is activated. The architectural state before execution of the handler code preserves the values of the remaining registers. The continuation address for `SYS` equals the instruction address plus 4.

The reply profile sets a signed status in EX. Zero means success, a negative number means an error. After success, A contains the returned identifier, B, C, X, Y contain four reply words. The kernel zeroes unused words. After an error, A, B, C, X, Y are zero. A service without an identifier uses A = 0 in the corresponding direction. The remaining user-code registers, including L, TP and the user SP, are returned unchanged. The compiler wrapper `SYS` declares six clobbered registers and an effect on memory accessible to the service. Service numbers, error codes, permissions, routing, locking and the identifier value are determined by the interface version of the specific kernel. The ISA defines exception entry and return.

Before the first nested exception, the kernel saves the hardware-accessible return state and the necessary registers on a protected stack or in the thread descriptor. A handler that calls an ordinary C function first ensures its stack alignment and argument area. On preemption at an arbitrary point, the kernel saves all clobbered user registers, including temporaries, the user SP, the continuation PC, ESTATUS and the address-space binding (PTBR, ASID). ZERO need not be saved. The user TP is restored on every thread switch. For an interrupt or a repeatable fault, the PC is taken from the saved architectural state according to the rules of the corresponding cause.

<a id="5-статический-образ-программы"></a>

## 5. Static program image

Profile `DCPU32-ELF1` is a design convention for ELF32 files with pre-resolved virtual addresses. It is identified jointly by the fields below. The value `EM_NONE` in this profile refers to a private toolchain and is not a registered processor identifier. The field format and segment table are defined by ELF gABI. [ELF Header](https://gabi.xinuos.com/elf/02-eheader.html) · [Program Header](https://gabi.xinuos.com/elf/07-pheader.html)

| Field | Required value |
|---|---|
| `e_ident` | ELF magic, class ELFCLASS32, order ELFDATA2LSB, version EV_CURRENT, OSABI System V = 0, ABI version = 0 |
| `e_type`, `e_machine`, `e_version` | ET_EXEC = 2, EM_NONE = 0, EV_CURRENT = 1 |
| `e_flags` | `0x44430101` — project signature and static profile version |
| `e_ehsize`, `e_phentsize`, `e_phnum` | 52, 32, from 1 to 65534 |
| `e_entry` | A user address multiple of 4. All 4 bytes of the first instruction are contained in the file part of the executable segment |

The loader accepts PT_LOAD records and skips PT_NULL. Other segment types are outside the scope of the profile. The section table is optional; loading is performed only from program headers. The static linker resolves all references in advance. Relocation numbers for ET_REL input objects are defined by the static linker extension. Dynamic linking and linker-mediated TLS access require separate extensions. [ET_REL format](llvm.md#перемещаемые-объекты)

PT_LOAD records are ordered by ascending virtual address. Their p_vaddr and p_offset are congruent modulo the page size (4096). The user loader ignores p_paddr. For PT_LOAD, the size `p_filesz` does not exceed `p_memsz`. All file ranges and the header table are entirely contained in the file. The end of each half-open address range is computed in extended arithmetic and does not exceed 2³². `p_align` equals 0, 1 or a power of 2; in the latter case `p_vaddr` and `p_offset` have equal residues modulo `p_align`. Loadable ranges do not overlap each other, the stack, or memory reserved by the environment. PF_R, PF_W, PF_X are permitted. W requires R. The profile forbids simultaneous W and X. An image with incompatible permissions within a single hardware protection unit is rejected. Before launch, the loader checks all conditions, copies `p_filesz` bytes and zeroes the remaining `p_memsz − p_filesz` bytes. It then sets the final permissions and ensures code visibility for instruction fetch according to the ISA rules, including by means of `FENCEI` where required.

With `-E` (`--export-dynamic`) or `--export-dynamic-symbol=NAME`, the linker publishes the exports of the main ELF. The second key accepts an exact name and may be repeated. An export is a root for `--gc-sections`. If exports are present or there is a reference from libc, the linker places `__dcpu32_program_exports` in a separate `PT_LOAD` with R permissions. At the start of the segment are two `u32` little-endian values with the table size in bytes and the number of entries. These are followed by pairs `u32` with the name offset from the start of the table and the virtual address of the definition. Names are sorted by bytes and terminated by NUL. The table is available after the ordinary ELF mapping, including with `execve`.

<a id="51-разделяемый-объект"></a>

### 5.1. Shared object

`dcpu32-ld -shared -soname libexample.so -o libexample.so example.o` creates an ELF32 `ET_DYN` for DCPU-32. This format has its own value `e_flags = 0x44430102` and preserves `EM_NONE`. The entry point is zero. `PT_LOAD` defines RX, R and RW segments with file data and BSS. Addresses in the tables are relative to the image. When placing the object, the loader adds the same shift `B` taking `p_align` into account. `PT_DYNAMIC` is contained in the file part of a separate R segment.

When assembling via `-shared`, the linker accepts ELF32 DCPU-32 `.so` along the path and via `-l NAME`. In each `-L` directory, the search first tries `libNAME.so`, then `libNAME.a`, and `-Bstatic` selects archives for the following regular `-l`. For each direct shared library in `DT_NEEDED`, its `DT_SONAME` or file name is recorded if `DT_SONAME` is absent. `--needed NAME` allows specifying a dependency manually. Entries follow the order of arguments; duplicate names are kept only once. In the current profile, all specified `.so` become dependencies, and the binding of an import to a symbol occurs at load time.

`PT_DYNAMIC` points to the `DT_HASH`, `DT_STRTAB` and `DT_SYMTAB` tables in ELF gABI format. If relocations are present, it also points to `DT_RELA`. By default, references to global and weak definitions with `STV_DEFAULT` visibility retain the symbol name. The guest loader takes into account definitions of the main program and previously loaded objects. The key `-Bsymbolic` records `DT_SYMBOLIC` and binds internal references to the library's definitions. `STV_PROTECTED` and hidden definitions retain local binding. The metadata preserves exported global and weak definitions and references to undefined symbols. For external references with a nonzero symbol index, the ABS32, PC26, PC18, HI22 and LO10 relocations from the ET_REL format are preserved. In PC26 and PC18 with symbol index 0, the addend `A` may specify an absolute target. Internal PC26 and PC18 with local binding are resolved at link time, since the common shift preserves distances.

| RELA type | Value |
|---|---|
| 6, RELATIVE | Write `B + A` into a 32-bit word |
| 7, RELATIVE_HI22 | Write the upper 22 bits of `B + A` into the LUI field |
| 8, RELATIVE_LO10 | Write the lower 10 bits of `B + A` into the ORI field |

For types 6–8, the symbol index is zero. Addition is performed modulo 2³². When writing instruction fields, the remaining bits are preserved. Relocations in final R and RX segments are marked `DT_TEXTREL`. They require writing to private pages before the final permissions are set. The key `-z text` rejects such an object at link time. The W^X boundary is set by the microkernel, and the user loader reads the object through the 9P file interface. The loader requires segments `PT_LOAD` separated by pages. The guest loader is available from [Rust and C](../os/user/README.md#динамическая-загрузка). [ELF dynamic section](https://gabi.xinuos.com/elf/08-dynamic.html) · [Linker implementation](../tools/dcpu32-rust/src/native_link/dynamic.rs)

<a id="6-начало-исполнения"></a>

## 6. Start of execution

When a static application starts, PC equals `e_entry`, user mode is active, L = 0. The loader passes in A the address of a separate start block aligned to 4. SP is a multiple of 16. The remaining registers, except TP, are zeroed. ZERO retains its architectural value.

The DCPU-32 microkernel places the 16-byte block of the first thread at the top of the already allocated stack. TP points to this block. The first 32-bit word contains `errno`, the second — a pointer to the head of the pthread cleanup handler list. The third word points to the pthread key values of the current thread. The fourth contains a pointer to the locale selected via `uselocale`. Zero in this word selects the global locale. All four words are initially zero. The initial SP is 16 bytes below TP so that the startup code can use the argument area of an ordinary call. `fork` copies the block with the parent's private memory, `exec` receives a new zeroed block. Loaders outside the microkernel may pass TP = 0 and SP at the top of the stack. In such an environment, libc uses a fallback single-thread block.

The start block consists of four 32-bit words.

| Offset | Contents |
|---:|---|
| 0 | Block version, for this profile 1 |
| 4 | `argc`, from 0 to INT_MAX |
| 8 | `argv`, address of an array of `argc+1` pointers, the last of which is zero |
| 12 | `envp`, address of an array of pointers terminated by zero |

Strings are represented as byte sequences with a 0 terminator. The arrays, strings and block belong to the program's address space and are accessible for the entire duration of its execution. For an empty list, the array contains a single null pointer. The entry point is the startup code, to which control is transferred without a return address. It creates TLS if necessary, sets TP according to the environment convention, and itself calls the C function, observing the rules of section 2. Process termination is performed according to the environment convention.

In the guest POSIX environment, the [startup archive](../os/user/README.md#запуск-c-программы) sets `environ`, calls `main` and passes its result to `exit`.

In a standalone image, the entry address, loading and initial stack are defined by the platform. Before the first ordinary C call, the startup code sets an aligned SP, prepares the static data and the argument area. Requirements for POSIX, libc, the file system, the scheduler and the kernel block format arise in the corresponding execution environment.

<a id="7-примеры-для-проверки-совместимости"></a>

## 7. Compatibility test examples

- **Different translators.** Build the calling code and the called function with different compilers, then repeat with the roles swapped. Check example `f` from section 3, the return of a 64-bit result, a structure via a hidden address, and the immutability of the original structure after modifying a copy of the parameter.
- **Variadic arguments.** Call `probe(1, 2, 0x1122334455667788LL, 3)` with prototype `probe(int, ...)`. After the named A, the cursor starts at `entry_SP+4`, reads 2 from the saved B, a pair from C/X, then 3 from `entry_SP+16`.
- **Switching.** Fill the registers with distinguishable values, call a service, preempt the thread in the handler and resume. After return, verify the status, the reply, the continuation PC and the saved registers. Separately check involuntary preemption between ordinary instructions.
- **Loading.** Run an image with separate RX and RW segments and a nonzero BSS. Check the initial permissions, the zeros in BSS and the contents of the block. In copies, change one attribute at a time — `e_flags`, the entry address, the table boundary, the end of the file segment, address overlap or W+X permissions. Each such image must be rejected before control is transferred.

<a id="8-измерение-производительности-будущей-реализации"></a>

## 8. Performance measurement of the future implementation

These scenarios define a verifiable workload and a preliminary regression threshold. The specific time depends on the host, the translator version and the implementation. Initial emulator results and baseline measurements are published in the [bench report](performance.md).

| Scenario | Fixed work | Verified outcome | Metric |
|---|---|---|---|
| Integers and branches | 1 000 000 iterations of `x=(1664525*x+1013904223) mod 2^32` at `x=1`. A branch on the high bit increments the population count | Final x = `0x15d54c41`, counter = 500492 | Ns per iteration, million completed guest instructions/s |
| Memory | 16 passes of reading and copying 1 MiB of aligned words between non-overlapping arrays. The source word with index i equals i XOR `0xdeadbeef` | All destination words equal the corresponding source words | MiB of copied data/s |
| Kernel entry | 100 000 successful calls of `SYS` from U to a minimal handler that increments the sequence number and returns | 100 000 replies, correct last number and restored SP | Ns per entry and return combined |
| Inter-thread IPC | Two ready user threads in different address spaces (different PTBR and ASID), one endpoint, a four-word message. 100 000 requests with a synchronous reply, one sequence number per pair | Matching number and four words in each reply, both threads completed the protocol | Ns per full request–reply exchange, including p50 and p99 over exchanges in a separate instrumented series |
| Atomic operations | In two series of 100 000 attempts, the initial word equals 0. In the first, CAS expects i and writes i+1 for i from 0 to 99999. In the second, CAS always expects 1 and attempts to write 2 | In the first series 100 000 successes, final 100 000. In the second 100 000 mismatches, final 0 | Ns per attempt, separately for the two outcomes |

Add two controls to these measurements. The first is to repeat IPC between threads of the same address space. The difference from the main series includes the cost of switching and of translation work. The second is to run 1 000 000 calls of a small guest function without inlining (CALL, ADDI A,A,1 and RET). With initial A=0 the result equals 1 000 000. For diagnostics, measure the number of instructions and the time per call.

**Application-level criterion for the OS stage.** Run a statically built user-space `wc -l` over a file of 1 048 576 consecutive lines `abcdefg\n` (LF is one byte, file size 8 MiB). Use the bytes of the disk image, a file service in a different address space, the library `read` and a real path through IPC. Check the exit code 0 and the number of 1 048 576 in stdout. Record the versions of the utility and libc, the block size, the image hash, the volume of actual reads and the number of inter-process calls. For a cold start, restore one snapshot before loading the file. For a warm start, preserve the file cache. Report separately the time from process start to exit and the MiB/s. This criterion requires working OS components and is separate from ISA acceptance.

For each run, pin the versions of the sources, the guest binary and the kernel (hashes), the release build command, the engine type, the memory parameters, the host CPU model, the OS and the frequency mode. On a single machine, pin the process to a single logical core and alternate the baseline and candidate binaries on the same image. The timer includes the execution of fixed guest work. Image loading, compilation, trace printing and result verification are performed outside the timer. Measure with the host's monotonic clock.

Make three warm-up pairs and at least 15 measured pairs. Save the raw durations and the number of operations actually performed. For each pair, divide the candidate's time by the baseline's time. The preliminary threshold is a median of ratios greater than 1,10. Before applying the threshold, compare the baseline build with itself twice using the same methodology. If the median in any such control differs from 1 by more than 0,03, the host conditions require stabilization. Separately repeat the series that crossed the threshold. A stable regression is reproduced in both series and is accompanied by a correct program outcome. The threshold is a policy for comparing two builds on a calibrated host. It does not specify the number of ISA instruction cycles.
