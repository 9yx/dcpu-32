English · [Русский](performance.ru.md) · [简体中文](performance.zh-Hans.md) · [日本語](performance.ja.md)

<a id="измерения-эмулятора-dcpu-32"></a>

# DCPU-32 emulator measurements

A single run of each scenario executes guest machine code in U with page translation and accesses the physical board through the bus port. To finish the test, the program executes SYS, and its handler in K — HALT. Both actions are among the commands. One machine instance serves the entire measured run. The source texts of the guest programs, the handlers and the initial registers are in the [bench](../benches/performance.rs).

<a id="воспроизведение"></a>

## Reproduction

Cargo and rustc are required. To reproduce the binding to CPU 0 on Linux, the following commands can be used.

```sh
taskset -c 0 cargo bench --bench performance > cached.log
DCPU_BENCH_CACHE=off taskset -c 0 cargo bench --bench performance > uncached.log
```

The value `DCPU_BENCH_SAMPLES` sets the positive number of measured series, by default 15. For each scenario, they are preceded by three warm-up runs of the host. Each run gets a new guest machine with 16 MiB of RAM and empty caches. The timer `Instant` covers only the call `Machine::run`. Preparing the images, setting up the mappings, filling the initial data and checking the results are performed outside this interval. The measurements include decoding and fetching, data access, guest loop branches and exception handlers. The bench checks for the absence of unexpected exceptions, the terminal state and the values characteristic of each workload. An incorrect result terminates the command with an error.

<a id="измеренный-хост-и-входы"></a>

## Measured host and inputs

The measurement was performed on 28 November 2026 on an Intel Core Ultra 9 185H, x86-64, ALT Workstation K 11.5, Linux 6.12.96-6.12-alt1. One logical CPU 0 was used, SMT sibling 5. The intel_pstate driver with the powersave governor and EPP balance_power allowed frequencies from 400 to 4800 MHz. Cargo bench build with optimization and thin LTO, rustc 1.97.0 (2d8144b78), LLVM 22.1.1. The SHA-256 of the measured executable is `33db45ddad76f773d227bdb66ab560e496e8c3cd1c9acb8e0dc13ab52683fb00`.

The same executable was used in both series. First the entire series was run with the decoding caches and TLB enabled, then with them disabled. The host was simultaneously doing other work, the frequency varied, and the measurement sequences of the two settings were not interleaved. The results provide initial observations for this host. Estimating the causal cost of switching PTBR/ASID and deciding on a regression will require paired runs and two control comparisons of the baseline with itself according to the [ABI protocol](abi.md).

<a id="нагрузки"></a>

## Workloads

- **alu** executes a million iterations of the generator from the specification, after each one branches on the high bit and increments a count of ones. `0x15d54c41` and 500492 are checked.
- **copy** copies 16 times 1 MiB in words from U via LDW/STW. After the last pass, all 262144 destination words are checked. The throughput counts the number of copied bytes once.
- **sys** makes 100000 calls from U, one handler increments B, sets a zero status and returns via ERET. The final B and the preservation of the banked stacks are checked.
- **ipc_split** and **ipc_shared** pass messages between two ready threads through the guest handler of a single endpoint. The client numbers 100000 requests, the server adds 7 to each of the four words and returns a reply. The client writes the replies to its log in U, and after the measurement the host verifies all 400000 words and both counters. The cost of these writes is included in the total time. The handler saves and restores eight registers, the user SP and the EPC. For separate spaces, both programs start at the same virtual address, each has its own physical code page, PTBR and ASID. For a shared space, the two threads use two code pages and two stacks of one PTBR/ASID. The short path fixes a single endpoint and a pair of ready threads. The shared-OS scheduler and arbitrary wait queues are absent in this experiment.
- **cas_hit** and **cas_miss** each perform 100000 CAS attempts in U on a single aligned word. The guest checks the returned old value on each iteration, and the host verifies the final word (100000 and 0 respectively) and the iteration count.
- **call** executes CALL a million times to a separate two-instruction function (ADDI and RET). The final A = 1000000 is checked.

<a id="результаты"></a>

## Results

Time per operation is the median of 15 full runs divided by the number of operations. Emulation performance is given in millions of completed guest instructions per second. For copy, one table operation is the copying of one byte.

| Scenario | Instructions | Cache on, ns/op | Cache off, ns/op | Cache on, M instr./s | Cache off, M instr./s |
|---|---:|---:|---:|---:|---:|
| alu | 5500494 | 65.47 | 75.76 | 84.01 | 72.60 |
| copy | 20971586 | 17.14 | 22.21 | 72.95 | 56.28 |
| sys | 800004 | 89.07 | 95.44 | 89.82 | 83.82 |
| ipc_split | 10800003 | 1437.78 | 1612.74 | 75.12 | 66.97 |
| ipc_shared | 10000003 | 1280.66 | 1479.74 | 78.08 | 67.58 |
| cas_hit | 600002 | 72.48 | 80.34 | 82.79 | 74.69 |
| cas_miss | 500002 | 56.31 | 65.26 | 88.79 | 76.61 |
| call | 5000002 | 53.18 | 61.29 | 94.03 | 81.58 |

The copy throughput was 55.65 MiB/s with the caches and 42.94 MiB/s with them disabled.

**Latency of a single exchange.** An additional instrumented run takes a timestamp before the client SYS and immediately after the return to U at the client's next command. Finding both boundaries adds a mode and PC check at each step. In this interval the server manages to receive the message, process it and return a reply through its SYS. From 100000 observations, nearest-rank order statistics are taken.

| Configuration | Cache on, p50 / p99, ns | Cache off, p50 / p99, ns |
|---|---:|---:|
| ipc_split | 1474 / 2694 | 1396 / 2212 |
| ipc_shared | 1148 / 2243 | 1232 / 1776 |

Application test `wc -l` from the ABI uses the guest library, the file service and the block path. [File read measurements](#чтение-файла-через-posix-сервер)

<details>
<summary>Raw durations of full runs, ns</summary>

```text
alu,on,64197116,64676113,66418574,64426869,67104213,89008050,83657256,65473671,69291542,68266786,68038991,64669177,63852269,62755460,61137103
alu,off,74289705,83697220,75603021,78227278,75763710,74452252,72563875,71333973,72428704,77089298,78012178,73830917,79175800,78447049,77350891
copy,on,274080767,273264472,275430082,286958143,288354974,285790649,288591845,305425518,291416035,273160023,280013500,287490754,292224286,298625243,288333256
copy,off,319975254,348883783,362668666,372522828,375144901,358152543,395430963,372629780,418623937,361067430,368707656,454845468,494773654,443915830,452761344
sys,on,8736689,8840182,8822507,8837051,9026983,8948683,8821070,8639508,8906801,8787819,9075480,9195537,9386990,9166379,8934693
sys,off,9256313,9352048,9490653,9800635,9374854,10424126,9520316,9610553,9509581,9679316,9488552,10548118,9628457,9544300,10230522
ipc_split,on,144334332,143777996,143007062,144544107,141534809,142955569,142395844,142813528,144819822,144261738,143350901,144240694,142279126,146927044,161908343
ipc_split,off,161376404,163299530,160436988,161274459,162273355,161514966,161473366,162333438,159155341,174164988,157290580,158208920,157097865,156242634,156250407
ipc_shared,on,224275330,187823247,204374533,171138264,131778053,129482722,128066447,126921401,127914789,137709530,127057716,127720962,127838595,126729033,125999286
ipc_shared,off,164633785,166260276,150798092,150094759,149241943,147709078,146289715,146672977,145783454,146474962,144959002,149216414,148694991,147973809,145243529
cas_hit,on,7100384,6824193,7185157,7284719,8929857,13393664,13656776,8065676,7203681,7051817,7247709,7602758,7178273,7244701,7603593
cas_hit,off,7879064,8009561,8066757,8028706,8105827,8036324,7884550,8243945,8016094,8133536,8104860,8033758,8094997,8009692,7996442
cas_miss,on,5613142,5543823,5602417,6209773,5466451,5612989,5704689,5631091,5776163,5715105,5832141,7239496,5661460,5564640,5596263
cas_miss,off,6501458,6492356,6590995,7284724,6530476,6411906,6609106,6400451,6527588,6515672,6562543,6526253,6453456,6517057,6573887
call,on,52914881,52425206,52911980,53067432,54442093,52770835,53097442,52815741,53338524,53471087,53177354,55624985,54472836,55945347,54382053
call,off,61320044,61286080,61205457,60849425,61083783,60364955,60856939,60666437,63574580,64303473,63702523,66243118,66951594,61231084,66617079
```

</details>

<details>
<summary>SHA-256 of the U and K machine images</summary>

```text
ARITH        5032b36517dda152479f94e590ccd83b226009a7c747372ec26ebb4cdb82e0b4
COPY         0c4946d3ee3a0788ff81907068cba65c94d86315157c28e21557dbdafd9f6333
CALL         943a467999ab96f00c15bee02d7c7fb40a8df3926b205a78ce86770fc819d29c
CAS_HIT      84ce6bb9e88c21d015b71e503cd78ea37f8e03ea32fbf0ff7768fdf8701b9628
CAS_MISS     e93384aec41e9123b4abde7b9c72a72100ddb8fffdb092704df377a95ac9a8fd
SYSCALL      62fa864ba9bfada9ba8d7073da40881dd6a32339845b53e22d49a1a0b3f84805
SYS_KERNEL   d1feef0ffe292ea302c6e23eda3bcd6e6d28262c65b0b5b185fb38cb4071aadf
IPC_CLIENT   1e82caecdf45e9b044835d13e0d21c51fb09d3b8563ef9f6766866f3a9b8eed9
IPC_SERVER   1735ce6c081903228781203e9c8f40251f445e094518cf27dce42e7c3a415777
IPC_SHARED_K cf4e8c0712e5bfee0768698cd45caba7564d5e1f1e7864d93d1fe3633eff5c94
IPC_SPLIT_K  feee3e2c89071147bb485267d1f7f1c4c7a8f97f1d2a7f6d2c7f70b7dc040c7a
HALT         19a6dab4637990ad90b767fd5b3ef63bbe8fc54d393976ce45362b2ce3a0e4b6
```

</details>

<details>
<summary>SHA-256 of the sources of the measured build</summary>

```text
Cargo.toml             8e441a9b8e41075c18b5d7eb499173822a8ec7f5ec34f99ce229877e520ff63a
benches/performance.rs a0bab199008ef8eaca9f8449aba35d92be1435e34c5f7a4bc4d3c280b5428e8d
src/assembler.rs       b0f2b0c6b7665ec48ca4ec683bfff340490710b52c4475c97e1791d2a97d4cbf
src/board.rs           ad18d6526a417f4cd9307a0c9befc3426ec7d2bc6cadd6b6dc802e20b8553b7e
src/cpu.rs             6a2edd33fcf964c9ba5c844a1840bcb47431e8bab09511958ce8085d365ddea2
src/isa.rs             79cfc55b08903daee16b4e7244717517f53ea9c01834c32353756732376cba8c
src/ports.rs           a7e8293bc22d94ab037f1034f9f7585dcbc420d6d5354b022e3ef8514df5f798
src/runtime.rs         fcd25aed7e106c864269cde888830d6f0fc37dd5a6e49aeaa5aa798d78d7c766
```

</details>

<a id="чтение-файла-через-posix-сервер"></a>

## Reading a file through the POSIX server

`make -C os bench-wc` loads the guest OS and launches a static `wc -l /data` through the shell. The command sequentially checks direct reading of the archive by the POSIX service and reading through a separate 9P2000.L server. Both runs use the same volume `ustar` and the same ELF `wc`, and the output contains separate hashes of the boot images, the instruction count and the time of each run. The file contains 8 388 608 bytes, eight bytes per line `abcdefg\n`. The buffer `wc` holds 4096 bytes, the disk sector — 512 bytes. [ABI criterion](abi.md#8-измерение-производительности-будущей-реализации) · [Launch scenario](../os/tests/programs.py)

The local POSIX and archive service adapters place the start of the buffer so that the payload of the reply `Rread` after the 11-byte header begins on a 32-bit word boundary. The offset exists only in the adapters' memory. In a paired run with one core, emulator, ELF `wc` and volume `ustar`, the number of guest instructions of the 9P profile dropped from 199 843 344 to 178 079 312 (10,9%). In both runs `wc` counted 1 048 576 lines and returned status 0. The direct profile executed 120 203 387 instructions. [Buffer `Rread`](../os/user/src/ninep.rs) · [Reply format](https://9fans.github.io/plan9port/man/man9/read.html)

When reading with multiple requests, the client rounds the intermediate size down to a whole word if the limit allows at least a word to be transferred. For example, at `msize = 4096` the intermediate request reads 4084 bytes, and the last one can use the full limit of 4085 bytes. This preserves the alignment of the offsets and the buffer when reading the ELF. The guest check `stty`, which repeatedly runs the utility from the archive volume, executed 69 844 282 instructions instead of 72 696 799 (3,9% fewer). In the pair, only the POSIX 9P service changed. The images used one emulator, microkernel, archive service, shell, `stty` and a byte-for-byte identical volume. [Read splitting](../os/user/src/ninep/mount.rs) · [Scenario `stty`](../os/tests/programs.py)

The original measurement below checked direct reading. The build `wc` and `dcpu32-user` 0.1.0 used rustc 1.100.0-dev (`0ef1bc386`) and LLVM 23.1.6 without C libc. One run of the release emulator with the cache enabled and 16 MiB of guest RAM on an Intel Core Ultra 9 185H, Linux 6.12.96, was pinned to logical CPU 0.

| Result | Value |
|---|---:|
| Lines printed by `wc` | 1 048 576 |
| Exit status | 0 |
| Emulator steps | 2 772 375 604 |
| Total run time | 40,471 s |
| Speed by file size | 0,198 MiB/s |

In the original build `0f3f472`, the server returned eight bytes per message. For this input, the protocol gives an estimated 1 048 576 data exchanges and one EOF request. The time includes boot, reading and system shutdown. For a full measurement protocol, a separate process interval and repeated series with a warm file cache remain.

| Artifact | SHA-256 |
|---|---|
| Volume `ustar` | `66649e8e50d8c5c1543cde610e65bc3288a9117b91ec1459e3786da452419880` |
| ELF `wc` | `0db456a291afa9d9d92994b1cf37d777f0a3528ce2cc4feeced79b7c726367fc` |
| RAM boot image | `75dbae35c891136a699a6e23865209f8fd4d39b0c1ad938ed33ac2716cbfc882` |

<a id="чтение-через-проверенный-буфер"></a>

### Reading through a verified buffer

With a buffer of 4096 bytes, the library sends one request per block, and the kernel copies the reply into an explicitly specified range of client memory. For a file of 8 MiB, this is an estimated 2048 data requests and one EOF request. Each data reply incurs one additional kernel entry for the copy. [Client read path](../os/user/src/client.rs) · [Buffer page verification](../os/kernel/src/dcpu32/memory.rs)

A repeated run with the same parameters on the same host returned 1 048 576 line feeds and status 0. The whole run took 1,507 s (5,309 MiB/s), 26,9 times faster than the baseline run. The emulator executed 126 700 563 steps. Both times were obtained in single runs.

| Artifact | SHA-256 |
|---|---|
| Volume `ustar` | `6df770c8a3d5708e1ef20146d2b2c0e4176f7ac40eaa85e0751e30245e76baf1` |
| ELF `wc` | `10c1c29b9de5051e1bc8228108dac31c90e49d7b099771fff622d73d551dbbd7` |
| RAM boot image | `fcbe138c633e5c14cb403f391397d71f479a1deefafc82128b1bfad320be7d70` |

<a id="подсчёт-lf-машинными-словами"></a>

### Counting LF with machine words

The counter processes the aligned part of the buffer in four-byte words. A mask determines the match with LF in each byte, and the counters within a word are summed after a group of at most 63 words. The unaligned edges are processed byte by byte. [Implementation and test](../os/programs/src/count.rs)

For comparison, two ELF `wc` were built with rustc 1.100.0-dev (`0ef1bc386`) and LLVM 23.1.6. The baseline is commit `2448ee5` with byte-by-byte counting. The loader `os-image` ran `wc` as the first client with parameters `--arg -l --arg /data`. The variants used the same emulator, kernel, file services and volume `ustar` with a single file of 1 048 576 lines `abcdefg\n`. All runs produced 1 048 576 LF and HALT.

For each profile, three warm-up pairs and 15 measured pairs were performed with alternating variant order. The host is an Intel Core Ultra 9 185H, Linux `6.12.96-6.12-alt1`. Processes are pinned to logical CPU 0. The emulator cache is enabled, and 16 MiB of guest RAM is allocated. Each measurement covers the entire launch of a new emulator process. Individual times on this bench ranged from 1,3 to 17,7 s. The instruction count was identical in all repetitions of each variant.

| Profile | Instructions before | Instructions after | Reduction | Median time before / after | Median paired ratio after / before |
|---|---:|---:|---:|---:|---:|
| Direct read | 142 167 995 | 113 573 819 | 20,11% | 1,843 / 1,547 s | 0,828 |
| 9P2000.L | 177 236 757 | 148 642 581 | 16,13% | 3,022 / 2,456 с | 0,849 |

<details>
<summary>Per-pair times and artifact checksums</summary>

```text
direct,baseline,1831631774,1940048748,1816235499,1880559221,1850687750,1644917359,1639152333,1644255242,1651670777,1765956662,1878974839,1890377503,1843129269,1904159173,1979993135
direct,words,1418366364,1549647263,1489889714,1576848302,12572489360,3755458013,1334275958,1378606682,1366861445,1400650689,1562953709,1546544658,1540194017,1558772859,1984643954
9p,baseline,3360850363,2838910428,3022059285,2826483570,16995214298,3771296213,3767365101,5338433222,5762838550,2837715429,3380840598,2496835829,2507684163,2415853352,2401097564
9p,words,2456374937,2439541323,2600289556,2398602452,2274395078,3004097048,2971877235,4764207476,17730745463,2293337507,3478166877,2473813561,2115116373,2163738103,1999042086
```

Times are given in nanoseconds. Adjacent rows of the same profile use the same pair order.

| Artifact | SHA-256 |
|---|---|
| Volume `ustar` | `3b751f8ca222a23431bd2bb4091bb33c5af14fc31d7629add9e8071a340b82b0` |
| Emulator | `f4180e6099ff25959cb87f4240a39337621279cc19bedc9d22577c2de1ad2a15` |
| Microkernel | `b7f7ae4bc1d7b1baf46fb15686a334d6ca6a93930f26512de4a821b7d19c9303` |
| ELF `wc` before | `e69f55f4f2aed24b4caf8bc5e4f2e73319180eb8e55059b9182e466fd5859ee6` |
| ELF `wc` after | `1911c185e65c1de5ef4c1337dd98b6e4a39a6b9ef75055a6795a84b63ea87f23` |
| Direct image before | `6634df18c25916ab8c8e8b82ec23cf652e547b576ffa2a004433f40f4c73f14c` |
| Direct image after | `172e4e2aeeeb1f46089da7cb42d3574c774d5125b1ded004cbc5bbbe38a7b5e0` |
| 9P image before | `3ec13c51bed95d528002432a29c2343adbcf5e75ad7579fa24daa334a8b51d40` |
| 9P image after | `d8485888d7eb0e40967dd9fee372c6d65ab41b8d2201af17cec47926c7b4550c` |

</details>

<a id="полная-страница-в-одном-ответе-9p"></a>

### Full page in a single 9P response

The local file transport allows `msize=4120`. This is enough for 4096 bytes of data and a `Rread` or `Twrite` header. Alignment of static buffers allows both pages to be checked before copying. If an old kernel or file server rejects the larger capacity, the client retries `Tversion` with 4096 bytes. A native test checks the contents of 4096 bytes in a single response. [End-to-end test](../os/tests/archive-ipc.py) · [Size negotiation](https://9fans.github.io/plan9port/man/man9/version.html) · [Read and write headers](https://9fans.github.io/plan9port/man/man9/read.html)

In a pair of runs, the baseline was built from commit `83767f8`. The same `wc -l /data`, a volume of 8 MiB and the emulator from the previous series were used. The kernel and file services of both builds were compiled with LLVM 23.1.6. Both runs returned 1 048 576 LF and reached HALT. Three mixed configurations were also checked, one each with the old kernel, the POSIX service or the archive service.

| 9P profile | Guest instructions | SHA-256 of RAM image |
|---|---:|---|
| Baseline | 148 643 827 | `92de5f27dfccd35aec5e503562ede3934b3a5cfc7f763546307f750effd6c612` |
| Limit 4120 bytes | 130 444 984 | `e2c62c500f26ad8f07176a21c7e99ba50b45643753d39e64338cf1a3c41ec5d1` |

The instruction count decreased by 18 198 843 (12,24%). This measurement covers the entire guest launch and records the number of completed instructions.

<a id="чтение-целых-секторов-в-выходной-буфер"></a>

### Reading whole sectors into the output buffer

During sequential reads, the archive can transfer aligned whole sectors directly into the output buffer. The PIO adapter writes the data after the disk command completes successfully. The last sector remains in the cache for the next read. Partial and unaligned reads, cache hits, and reads from devices without a guarantee that the buffer is preserved on error use the cache. On failure after successful sectors, the archive returns the length of the read prefix and preserves the rest of the output buffer. [Archive read](../os/user/src/archive.rs) · [Block device port](../os/user/src/block.rs)

The comparison with commit `aaa3b36` uses the same `wc -l /data`, a volume of 8 MiB, the emulator, the microkernel and the POSIX service. Both variants of the archive service were compiled with LLVM 23.1.6. Each variant twice returned 1 048 576 LF and reached HALT.

| Archive read | Guest instructions | SHA-256 of RAM image |
|---|---:|---|
| Via cache | 130 444 984 | `e2c62c500f26ad8f07176a21c7e99ba50b45643753d39e64338cf1a3c41ec5d1` |
| Direct read of whole sectors | 120 147 619 | `10581337ce7bf2fbdd7d60e6eaedf683db4339284ef443bed68992fb2d45e7f5` |

Over the entire guest launch, 10 297 365 fewer instructions were executed (7,89%).

<a id="перенос-профиля-горячих-блоков-между-запусками"></a>

## Transferring the hot-block profile between runs

The profile was trained on a cold 9P boot up to the shell prompt and the command `wc -l /data` followed by `exit`. The volume contains 8 MiB of lines `abcdefg\n`. Blocks are ranked by the number of completed guest instructions across all their executions. The same list is checked on an independent boot with the command repeated and on `cksum /data`. The working interval includes shell parsing of the command, execution, file input and OS termination.

| Interval | Completed instructions | First 16 blocks | First 64 | First 256 |
|---|---:|---:|---:|---:|
| Boot up to prompt | 1 333 169 | 75,73% | 82,35% | 86,78% |
| Repeated wc | 131 592 860 | 71,77% | 80,91% | 91,61% |
| Control cksum | 227 306 591 | 24,83% | 29,98% | 36,10% |

Coverage is the share of retired instructions that fell within the selected blocks. Of the 36,10% coverage in `cksum`, the microkernel contributed 22,22 percentage points, the archive service 6,96, and the POSIX service 6,92. One way to estimate workload concentration is to rank the blocks after `cksum` has finished: its own 256 hottest blocks cover 95,23% of the workload interval. This is a retrospective estimate. The speedup, compilation cost, and time to reach the JIT threshold require a separate measurement.

The profiler receives the instruction word after it completes successfully. A block ends at a control-flow instruction, CSR write, TLBI, FENCEI, WFI, HALT, page boundary, exception or phase change. Its identifier includes the SHA-256 of the source ELF, the file offset and the length. The CPU mode, virtual address and exact bytes of the executed sequence in the executable segment are used for binding. Zero or several matches leave the instructions in the coverage denominator. In each run, one instruction during boot remained unbound.

The driver compares the UART output, halt state, steps and completed instructions with the reference emulator under the same event sequence. In the measured image, `wc` output `1048576 /data`, and `cksum` output `95167439 8388608 /data`. The SHA-256 of the RAM image is `752cdd895bea593911e03fac055a8757014b1671a2384e08e0846f2c8a41044d`, and of the volume `5649ddd753b7f501698299a610584474ce117470631cd542c1d98f2daba22a93`.

Reproduction requires the project's guest compiler, Python 3 and the `cksum` utility. The last driver argument specifies a new directory. Copies of the ELF, image and disk, hashes, raw profiles, the recorded block list and per-phase results are saved there.

```sh
make -C os boot-9p-binaries shell-programs image-tool
cargo build --locked --release --bin dcpu32 --example block-profile
python3 scripts/profile-transfer.py target/profile-transfer-run
```

[Profiler](../examples/block-profile.rs) · [Scenarios and checks](../scripts/profile-transfer.py) · [Block matching and coverage calculation](../scripts/profile_blocks.py)

<a id="сравнение-блочного-и-пошагового-исполнителей"></a>

## Comparison of block and step executors

A single release binary executes one command in two modes. The baseline uses the regular interpreter with TLB and per-instruction cache enabled. The candidate adds `--block-cache`. In each process the caches are initially empty. The interval covers emulator launch, OS boot, command processing and HALT. The driver checks the full UART output and the CPU status line, and compares the step and completed-instruction counters with the bench manifest. For each workload, 3 warm-up pairs and 15 measured pairs are performed with alternating order. Two control series execute the baseline in both halves of the pair.

Reproduction requires the directory with the result of `scripts/profile-transfer.py`. Select an available host logical core via `--cpu`. The last positional argument specifies a new file for raw durations, hashes and median paired ratios.

```sh
cargo build --locked --release --bin dcpu32
python3 scripts/bench-block-cache.py target/profile-transfer-9p target/release/dcpu32 wc target/wc-blocks.jsonl --cpu 0
python3 scripts/bench-block-cache.py target/profile-transfer-9p target/release/dcpu32 cksum target/cksum-blocks.jsonl --cpu 0
```

Measured on an Intel Core Ultra 9 185H, Linux 6.12.96, powersave governor. Processes `wc` are pinned to logical CPU 20, `cksum` to CPU 21. The SHA-256 of the executable is `dc5890c88bb736cbe022676e90ad463c784c6346b76defc1924fd1bc58f1fe06`. For both modes, the RAM and disk images from the profile transfer experiment above were used. Block selection occurs during execution. Each series starts without a training profile.

| Command | Guest steps (all completed) | Baseline median, s | Blocks median, s | Median paired time ratio | Median paired CPU-time ratio |
|---|---:|---:|---:|---:|---:|
| wc -l /data | 132 926 029 | 5,444 | 3,764 | 0,703 | 0,703 |
| cksum /data | 228 639 760 | 9,400 | 6,392 | 0,698 | 0,698 |

For `wc`, the control ratios of time to itself were 1,017 and 1,010. On this host, the full run with the block cache took 29,7% less time by the median of pairs. For `cksum`, the control ratios were 1,089 and 0,984. The first control exceeded the established tolerance of ±3%, so the magnitude of the gain on this workload remains uncertain. In all 216 runs, the bench obtained the expected output, HALT and consistent counters.
