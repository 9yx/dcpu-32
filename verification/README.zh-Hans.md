[English](README.md) · [Русский](README.ru.md) · 简体中文 · [日本語](README.ja.md)

<a id="исполняемая-спецификация-на-lean"></a>

<a id="executable-specification-in-lean"></a>

# Lean 中的可执行规范

该包使用 Lean 4.35.0 及其标准库。构建检查定理、运行测试示例，并构建跟踪输出程序。从项目根目录：

```sh
cd verification
lake build
lake exe trace 5 1211367423 1215299585 75513856 1086865408 3355443200
```

`trace STEPS WORD...` 接口接受预算和映像的 32 位字作为十进制数。映像从地址零加载到 64 MiB 的 RAM 中，采用小端序。附加参数 `N:rx:BYTE` 和 `N:tick:US` 指定索引为 N（从零开始）的步骤之前的外部事件。在单个边界处，参数的顺序被保留。参数 `disk:SECTORS:rw` 或 `disk:SECTORS:ro` 附加给定大小的零介质。默认没有磁盘。停止的核心、致命错误或没有活动请求的等待会在最后一个完成的步骤后终止跟踪。

每个步骤之后的行包含 34 个十进制数：

```text
PC K IE PHASE r0 … r15 TVEC EPC ESTATUS CAUSE BADADDR PTBR ASID USP IP KSP TAG PA BYTES VALUE
```

对于内核模式，K 等于 1。PHASE 取值 0（运行）、1（等待）、2（停止）、3（致命）。对于写入 RAM，TAG 等于 1；对于 MMIO 读取，等于 2；对于 MMIO 写入，等于 3；当没有效果时，最后四个字段均为零。在写入时，输出在事务宽度内实际传输的值。不成功的事务不产生效果。从仓库根目录运行 `python3 scripts/conformance.py --build` 来构建 Rust 和 Lean，并比较有缓存和无缓存的跟踪。没有 `--build` 时，脚本使用已构建的二进制文件。`--case NAME` 参数选择单独的场景，例如 `--case uart-overflow-fifo-and-ack`。对于多个场景，重复该参数。

<a id="проверенные-свойства"></a>

<a id="verified-properties"></a>

## 已验证的属性

| 定义或定理 | 具体检查什么 |
| --- | --- |
| [Isa.lean](Dcpu/Isa.lean)、`signed_sx` | 对于任何宽度从 1 到 32 位的字段，符号扩展保留其整数值。跟踪检查有符号字节和半字加载、极端立即数操作数，以及具有最小 I18 和 J26 偏移的分支。|
| [Carry.lean](Dcpu/Carry.lean)、`add_pair`、`sub_pair` | 对于任意两对字，ADD 或 SUB 与无符号比较 SLTU 的序列给出模 2⁶⁴ 的精确和或差。定理 `add_carry` 和 `sub_borrow` 定义低字的进位和借位的贡献。|
| [Shift.lean](Dcpu/Shift.lean)、`shl_product`、`shr_quotient`、`asr_signed_quotient`、`asr_sign_extend` | 对于任意两个 32 位字，移位量等于第二个操作数对 32 取模的余数。SHL 乘以模 2³² 的 2 的幂，SHR 除以无符号值，ASR 除以有符号值并向下舍入，并用符号填充高位。|
| [Divide.lean](Dcpu/Divide.lean)、`divu_remu_dividend`、`divs_rems_dividend` | 商和余数通过公式 `y·q+r` 重构被除数：对于无符号对是精确的，对于有符号对是模 2³² 的。所有四条指令对除以零的结果，以及有符号对对于 −2³¹ / (−1) 的结果，都单独验证。|
| [Multiply.lean](Dcpu/Multiply.lean)、`mulhu_mul_product`、`mulhs_mul_product` | 对于任意两个 32 位操作数，字对 `MULHU:MUL` 给出精确的无符号乘积，`MULHS:MUL` 给出有符号乘积的 64 位二进制补码表示。|
| [Multiply.lean](Dcpu/Multiply.lean)、`unsigned_mul_fits`、`signed_mul_fits` | 无符号乘积恰好能放入一个字中，当且仅当 MULHU 为零。有符号乘积恰好落在从 −2³¹ 到 2³¹−1 的范围内，当且仅当 MULHS 等于低字右移 31 位的 ASR 结果。|
| [Memset.lean](Dcpu/Memset.lean)、`memset_word_writes_four_bytes`、`runtimeMemset_byte`、`runtimeMemset_word_address` | `ANDI` 和 `MUL` 将低字节复制到字的所有四个位置。前缀、32 字节块和尾部填充的模型精确地填充指定的 RAM 范围。每个宽写入都是对齐的，可由 32 位地址表示，并且如果整个缓冲区适合地址空间，则适合单个页面。|
| [Isa.lean](Dcpu/Isa.lean)、`decode_encode` 和 `encode_decode` | 解码器接受的 32 位字与具有有效代码和保留位的指令之间的互逆转换。`fieldsR`、`fieldsI` 和 `fieldsU` 分别验证从打包值 | 中提取字段
| [NativeRelocations.lean](Dcpu/NativeRelocations.lean) | 对于任意 32 位字，证明了在任意掩码下写入新位、保留掩码外的位，以及当原始 ORI 的位 17:10 为零时通过 LUI/ORI 对重构地址 S + A。对于 PC18 或 PC26 有符号范围内的任意对齐 δ，证明了在写入重定位字段后，函数 `relativeTarget` 产生 PC + 4 + δ。对于任意 PC 和任意字段值，证明了相反方向：解码目标与 PC + 4 之间的差模 2³² 是四的倍数，并位于相应的有符号范围内。该模块的所有七个公开定理都由 Lean 内核检查；对于 PC18 和 PC26，两个方向都使用模 2³² 的算术。在模型中执行时，同一函数计算采用的条件分支、JMP 和 JAL 的地址。C++ 和 Rust 实现由后端端到端测试检查。|
| [JumpTable.lean](Dcpu/JumpTable.lean)、`jump_table_guard`、`jump_table_index_truncation`、`jump_table_word`、`step_jump_from_register` | 在原始位宽中对差值进行无符号比较，恰好接受有序有符号区间的键。如果对齐表适合 32 位地址空间，则接受的 64 位索引在截断下被保留，并寻址表内的整个对齐字。如果读取 `JALR ZERO,r,0` 且没有待处理的 IRQ，则对齐目标成为 PC，并在跳转本身记录未对齐错误。在两种情况下，L 都被保留。|
| [Proofs.lean](Dcpu/Proofs.lean)、`step_zero`、`zero_discards` | 在每个成功步骤之后，ZERO 读取为零；通过寄存器端口向 ZERO 写入值会保留状态 |
| `user_access_witness`、`user_ram_read` | 在 U 中的成功访问已通过对齐、表遍历以及 PTE 和物理目标权限检查；获得的结果对应于执行的事务。对于 RAM 读取，显示确切的物理地址和读取的字节 |
| [MmuProofs.lean](Dcpu/MmuProofs.lean)、`user_pte_matrix`、`walk_indices_in_page`、`table_word_in_ram`、`rejected_user_pte`、`user_executable_outside_ram` | 对于任意帧号，权限表 U 指定了取指、加载、存储和 CAS 的有效 PTE。两个遍历索引都落在表内，读取一个字需要完整的对齐 RAM 页。对齐检查后的权限拒绝产生 PageFault，而通过 RAM 之外的有效可执行页进行访问会在事务之前产生 AccessFault。Rust 测试枚举了每种访问类型下 PTE 低位所有 4096 种组合，并用之前的 TLB 内容检查重复执行。|
| `user_frame_isolation` | 在 U 中执行存储或 CAS 时，已发放物理帧集合之外的每个字节都保持其值。前提条件是通常的访问宽度，以及 PTE 权限与进程帧集合的正确对应关系。特别地，如果内核、另一进程和页表的帧未被发放用于写入，则它们的内存受到保护 |
| [Cas.lean](Dcpu/Cas.lean)、`step_cas_ram`、`read_written_word`、`cas_non_ram_fault` | 在取指成功、允许的 RAM 访问且无待处理 IRQ 时，一个 CAS 步骤通过寄存器端口返回旧字。地址、期望值和新值在目标寄存器更新之前取得，包括操作数重合的情况。当比较匹配时，读回得到小端序的新字。当不匹配时，RAM 保持不变。在 RAM 之外，CAS 在事务之前返回 AccessWrite 并涉及设备。这些迹检查操作数重合、ZERO，以及失败 CAS 后 UART 字节的保持。|
| `file_end_marker_faults` | 文件末尾之后的页标记，带有任意三个保护位和任意帧字段号，会在任何对齐的 U 访问的事务之前导致 PageFault。POSIX 信号的选择和文件的释放由客户机测试检查。|
| `kernel_translation`、`kernel_mmio_private` | K 直接使用物理地址。用户地址转换不允许在板上的设备和定时器页上进行设备事务 |
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`timer_uart_input_commute`、`input_batch_timer_uart_commute` | 在板模型中，在单个数据包内交换相邻的 TICK 和 RX 会保持状态，包括在 FIFO 溢出时。场景 `timer-before-uart-at-boundary` 和 `uart-before-timer-at-boundary` 在定时器触发并同时接收两个字节时，用 Rust 比较两种顺序。|
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`timer_ticks_coalesce` | 在板模型中，两个相邻的 tick 之间没有 CPU 步骤，等价于一个 tick 加上它们的和，前提是区间之和适合 64 位。NOW 计数器本身可能溢出。场景 `timer-wrap` 和 `timer-wrap-coalesced` 在 NOW 溢出和定时器触发的边界处，用 Rust 比较两种时间馈送。|
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`irq_pending_by_source`、`irq_write_mask`、`irq_ack_selected` | 对于定时器、UART 和 PIO 磁盘，每个 IP 位由其自身的源和自身的掩码位决定。写入掩码保持设备状态。IRQ_ACK 仅改变选定的标志，包括来自被掩码源的请求。场景 `irq-ack-with-three-pending-sources` 用 Rust 比较三个同时请求的投递和确认。|
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`timer_tick_before_deadline`、`timer_tick_at_deadline`、`timer_tick_keeps_pending`、`timer_acknowledge_and_cancel`、`timer_snapshot_survives_tick` | 截止时间之前的 tick 减少剩余计数并保持 IRQ 请求。在边界处及之后，活动的定时器引发请求并将剩余计数清零。后续 tick 保持请求。确认保持计数，取消则停止它。读取高字返回读取低字时取得的快照。场景 `timer-snapshot-across-low-word-wrap` 用 Rust 比较跨越 2³² 边界读取两半。|
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`uart_receive`、`uart_receive_bounded`、`uart_read_data`、`uart_acknowledge` | 如果有空间，输入字节被追加到 FIFO 的末尾。溢出时，队列完全保持，并设置溢出标志。读取移除最旧的字节，空队列返回 `0xffffffff`。通过 IRQ 控制器或 UART 寄存器确认 UART 会清除溢出并保持队列。场景 `uart-overflow-fifo-and-ack` 用 Rust 比较所有 256 次读取、确认后的 IRQ 电平以及空队列指示。|
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`pio_read_sector`、`pio_write_sector`、`pio_read_only_write` | 读取将所选扇区的 128 个字复制到窗口，并保持介质。成功的写入将 128 个窗口字传输到所选扇区，并保持所有其他地址。对可用的只读介质进行写入返回代码 3，并且只改变命令完成状态。迹比较检查扇区边界处、相邻扇区的字，以及在两种 Rust 缓存模式下的写入拒绝。|
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`pio_rejects_command_while_done`、`pio_missing_media`、`pio_out_of_range`、`pio_flush`、`pio_acknowledge` | 新命令在先前命令被确认之前被拒绝。介质缺失优先于 LBA 检查，READ 或 WRITE 上的越界访问优先于写保护和 I/O 错误。FLUSH 取决于适配器结果，并保持可见的磁盘字和缓冲区。通过 DISK_ACK 或 IRQ_ACK 确认会清除 DONE 并保持 RESULT。`disk-range-ack-and-flush` 迹检查 LBA 在介质之外的 READ 和 FLUSH、确认后读取 RESULT 以及 IRQ 状态。|
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`pio_lba_low_write`、`pio_lba_high_write` | 写入 LBA 的任一半在后续寄存器读取时只改变该半部分。场景 `disk-sparse-high-lba` 用 Rust 比较在稀疏镜像中对扇区 1 和 2³² + 1 的写入、FLUSH 和读取。测试 `file_disk_validates_persists_and_reopens` 在客户机 FLUSH 后立即单独读取文件，并在重新打开后检查两个扇区。|
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`pio_backing_failure`、`pio_backing_failure_irq` | 如果 READ、WRITE 或 FLUSH 到达存储并收到错误，在模型中只有 DONE 和 RESULT 改变。当源被使能且掩码允许时，磁盘请求可见。通过 DISK_ACK 确认会清除请求，代码 4 仍从 RESULT 读取。Rust 测试 `adapter_failure_preserves_window_and_exposes_result_four` 为所有三个命令提供适配器拒绝，并检查 RESULT 和数据窗口的保持。|
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`step_pio_busy_store` | 当取指成功且无待处理 IRQ 时，从 K 向 DISK_CMD 执行 STW 写入且 DONE 置位会产生 AccessWrite，并在原始 PC 处停止处理器。板状态和 RAM 保持不变，且没有总线效应。场景 `disk-busy-command-fault` 用 Rust 先比较成功的命令，再比较写入拒绝。|
| `user_fault_precise` | 在 U 中执行可执行指令错误且无待处理 IRQ 时，保持 GPR、USP、KSP、RAM、ASID、PTBR 以及整个板。陷阱上下文包含原始 PC、原因和地址；控制转移到 K 的 TVEC，IE=0 |
| `sys_eret` | 在上下文保持且延续地址对齐的情况下执行 SYS 和 ERET 会恢复 U、设置 IE、从 PC+4 继续，并保持用户数据。命令之间处理程序的执行必须保持此上下文 |
| `wfi_boundary`、`waiting_without_pending`、`waiting_resume_masked` | `WFI` 以 PC+4 完成指令。睡眠的处理器等待非零 IP。当 IP≠0 且 IE=0 时，它从延续地址执行正常步骤。|
| `irq_preempts_fetch`、`irq_eret`、`kernel_fault_stops` | 使能的 IRQ 绕过取指并保持 PC、模式、寄存器和板。进入时选择 KSP 并清除 IE。在上下文保持且 EPC 对齐的情况下执行 ERET 会恢复 PC、模式和栈指针。在 K 中同步错误且无待处理 IRQ 时，处理器进入 Fatal 并保留原始 PC。迹比较检查在无效字之前的 IRQ 进入，以及在源被掩码时同一字上的致命错误。|
| `replay`、`replay_resume` | 该转换是确定性的；对于任何事件包序列，保存中间状态并恢复执行产生的最终状态与连续运行相同 |
| [SharedFrames.lean](Dcpu/SharedFrames.lean) | 设置映射、继承、释放和替换保持帧的占用位、引用计数和映射列表的一致性。释放最后一个引用使帧空闲。当 `MAP_FIXED` 具有不同的所有者且帧空闲时，旧数据仍可供所有者访问，新映射收到零。当帧不可用时，模型返回拒绝。|

[Dcpu/Examples.lean](Dcpu/Examples.lean) 执行三个已发布的小镜像和来自[控制规范](../docs/conformance.zh-Hans.md)的八个保护场景，包括写入拒绝和重试、ASID 重用、CAS、特权、错误排序、硬件 IRQ、WFI 以及致命处理程序错误。这些是具有具体初始状态的独立可检查示例。

`user-jump-table-*` 中的九个场景比较 Lean 和 Rust 迹。它们在 U 中执行范围检查、从只读页加载以及间接跳转。场景包括表未命中、关键边界值和目标错误。对于被拒绝的键，表页不存在，因此对其的任何访问都会改变结果。定理涵盖算术和机器步骤。LLVM 表生成及其地址的链接由单独的机器测试检查。[迹比较](../scripts/conformance.py) · [LLVM 机器测试](../tools/llvm-dcpu32/tests/machine/check.py)

在检查 `fencei-alias-new-code` 时，内核替换已取指的机器字，执行 FENCEI，并在同一页的不同虚拟地址处返回 U。程序执行新字。在 `fencei-alias-illegal` 中，新字在重新取指地址处引发 Illegal。在启用和禁用缓存的情况下，两种迹都与 Rust 比较。

<a id="границы-модели"></a>

<a id="model-boundaries"></a>

## 模型边界

`memset` 模型按阶段指定对 RAM 的写入。定理涵盖内存内容和地址算术。页可用性由活动的 MMU 检查单独确定。汇编指令的执行，包括跳转和指针返回，由[运行时端到端测试](../tools/llvm-dcpu32/tests/check.sh)检查。

`memcmp` 模型涵盖对短于 16 字节的缓冲区以及低两位不同的地址选择逐字节路径。对于其他缓冲区，它先比较字节直到对齐，然后比较字，再比较剩余的逐字节部分。定理 `memcmp_buffer_first_mismatch` 证明第一个差异的偏移与任意长度的逐字节搜索匹配。对于相等的缓冲区，结果为 `none`。定理 `memcmp_word_access` 确立每对字读取的对齐，以及所有四个字节都落在给定长度内。RAM 模型中的地址用自然数表示；一个 16 字节的块由四次字比较表示。[Memcmp.lean](Dcpu/Memcmp.lean)

[Tlb.lean](Dcpu/Tlb.lean) 描述了一个单独的 TLB 模型，具有 256 个由 ASID 和虚拟页标记的槽。已证明具有不同标记的冲突产生未命中，`TLBI` 刷新当前 ASID 并保持其他 ASID 的查找结果。`translate_after_tlbi` 证明在刷新后的任何访问中，转换与当前表的遍历匹配。场景 `asid-collision-and-revoke` 比较 Lean 和 Rust 迹，包括切换到具有相同索引的 ASID、ASID 重用以及权限撤销。

[DecodeCache.lean](Dcpu/DecodeCache.lean) 按物理字号对 256 个解码缓存槽建模。条目存储机器字、解码后的指令以及它们对应的证明。`probe_matches` 证明缓存结果与刚读取的字的解码匹配。`step_matches` 确立对于这种缓存的任何内容，一步的架构状态相等，包括 IRQ、等待和异常。`fetch_fault_keeps_cache` 在取指检查失败时保持缓存，`fencei_clears` 证明执行 FENCEI 时完全刷新。

[Machine.lean](Dcpu/Machine.lean) 描述所有指令、IRQ 进入、精确异常传递和等待模式。[Memory.lean](Dcpu/Memory.lean) 在每次用户访问时执行完整的两级页表遍历。基础迹模型始终看到当前 RAM 内容并使用当前页表。解码缓存证明使用相同的遍历。为了与缓存机器比较，程序必须执行规定的 FENCEI 和 TLBI。隔离假设要求微内核正确设置权限，并且不授予对受保护表或帧的访问。显式共享的页根据授予的权限保持可访问。

共享帧模型将映射列表与占用位和计数器分开存储。定理假设被移除的映射存在、子映射尚不存在，并且继承期间计数器适合一个字节。模型用任意数表示帧内容，并接受调用方对新帧可用性检查的结果。多帧容量检查以及与页表的集成由[微内核测试](../os/kernel/src/dcpu32/memory/anonymous.rs)和[客户机场景](../os/user/src/bin/vm-probe.rs)检查。

[Board.lean](Dcpu/Board.lean) 指定定时器、UART、IRQ 控制器和 PIO 磁盘的确定性模型。客户机看到原子扇区更新；设备不执行 DMA。终端效果按发送顺序存储，外部磁盘拒绝可由模型状态设置。主机文件系统、实时、OS 适配器以及外部内核正确性的属性不在证明范围内。迹在执行程序上比较 Rust 与 Lean；这里的通用定理指 Lean 定义。
