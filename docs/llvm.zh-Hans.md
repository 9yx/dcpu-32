[English](llvm.md) · [Русский](llvm.ru.md) · 简体中文 · [日本語](llvm.ja.md)

<a id="нативный-backend-dcpu-32-для-llvm-2316"></a>

<a id="native-dcpu-32-backend-for-llvm-2316"></a>

# LLVM 的原生 DCPU-32 后端 23.1.6

`libDCPU32.so` 模块在 LLVM 中注册 `dcpu32` 目标。`llc` 接受 LLVM IR 或位码，将值分配到 DCPU-32 寄存器，并生成汇编或带有 DCPU-32 机器码的 ELF32。对象之间的调用使用处理器 ABI。[ABI 规范](abi.zh-Hans.md)

<a id="сборка-и-запуск-приложения-на-rust"></a>

<a id="building-and-running-a-rust-application"></a>

## 构建并运行 Rust 应用程序

构建 Rust 应用程序使用项目 rustc 的内置 `dcpu32-unknown-none-elf` 目标 1.100.0 和原生 LLVM 模块 **23.1.6**。首先按照说明构建编译器并导出 `RUSTC`。[构建 sysroot](../tools/rustc-dcpu32/README.zh-Hans.md)

```sh
tools/rustc-dcpu32/guest-build.py build --release --manifest-path guest/hello/Cargo.toml --bin hello \
    --target dcpu32-unknown-none-elf --target-dir target/guest
target/release/dcpu32 asm examples/handler.s /tmp/handler.bin
target/release/dcpu32 run /tmp/handler.bin 100000 \
    --user target/guest/dcpu32-unknown-none-elf/release/hello --arg --upper --arg rust
```

客户机打印 `hello: RUST`。`dcpu32-rust build` 驱动程序使用相同的 Cargo，并允许你选择输出文件名。对于没有清单的源文件，可使用 `tools/llvm-dcpu32/build-rust.sh INPUT.rs OUTPUT.elf` 包装器。[构建应用程序](rust-apps.zh-Hans.md)

<a id="интерфейс-llvm"></a>

<a id="llvm-interface"></a>

## LLVM 接口

```sh
bin=$("$LLVM_CONFIG" --bindir)
plugin="$PWD/target/llvm-dcpu32/libDCPU32.so"
"$bin/llc" -load "$plugin" -march=dcpu32 -mtriple=dcpu32-unknown-none-elf \
    -O2 -verify-machineinstrs -filetype=obj input.ll -o input.o
LD_PRELOAD="$plugin" "$bin/llvm-mc" -arch=dcpu32 -triple=dcpu32-unknown-none-elf \
    -filetype=obj support.s -o support.o
target/release/dcpu32-rust link app.elf input.o support.o
```

其中一个对象需要一个全局符号`_start`。要获取列表，请指定`-filetype=asm`和`-o input.s`。架构通过`llc`上的`-march`或`llvm-mc`上的`-arch`显式设置。对于Linux上的`llvm-mc` 23.1.6，模块通过`LD_PRELOAD`加载。标准LLVM MC指令允许描述节、全局符号和类型。LLVM MC接受每条51硬件DCPU-32指令、`[SP+16]`内存形式以及伪指令`LI`、`LA`、`SET`、`JSR`、`RET`。

该目标使用小端数据布局 `e-m:e-p:32:32-i64:64-n32-S128`、32 位指针、16 字节的栈对齐、静态寻址和小代码模型。SelectionDAG 选择原生整数操作、有符号和无符号加载、分支和调用。调用代码支持寄存器保存、栈参数、64 位值的偶数槽位、可变数量的参数、`sret` 和 `byval`。对于对齐 RAM 的原子更新，使用 `CAS` 和 `FENCE`，包括在保留相邻字节的同时更新字的一部分。原生原子配置涵盖 8、16 和 32 位。对 `float`/`double` 的操作以及某些涉及 `i64` 的操作需要为 DCPU-32 构建的 compiler-rt 函数。运行时包括 `memcmp`、`bcmp`、`memcpy`、`memmove`、`memset`、`strlen` 以及 `SYS` 网关。

当两个指针都已对齐或可在相同前缀后变为对齐时，汇编 `memcpy` 以四个 32 位字为块移动数据。当对齐方式不同时，它每次迭代复制四个字节。`memmove` 将此路径用于前向复制。对于这两个函数，链接器在运行时回退实现之前，从应用程序和 `compiler_builtins` 中选择实现。[运行时代码](../tools/llvm-dcpu32/runtime.s)

对于大缓冲区，`memset`通过字节写入推进到对齐地址，然后以32字节的块填充内存并写入剩余部分。短缓冲区逐字节填充。当长度为零时，该函数立即返回原始指针。当安装的运行时包含`.text.memset`节时，标准Rust链接器优先选择此实现，而不是来自`compiler_builtins`的弱`memset`。来自应用程序对象的强符号保持优先级。

在机器测试中，填充 64 KiB 需要 **22 592** 条完成的客户机指令，包括启动和结果验证。来自同一 sysroot 的弱 `memset` 需要 **49 249** 条指令。减少量为 **54,1%**。[机器测试](../tools/llvm-dcpu32/tests/memset.s) · [验证命令](../tools/llvm-dcpu32/tests/check.sh) · [LLVM 契约](https://llvm.org/docs/LangRef.html#llvm-memset-intrinsics)

当缓冲区可通过单字节前缀对齐时，`memcmp` 和 `bcmp` 每次迭代比较四个 32 位字。在字内首次不匹配时，`memcmp` 按最低的不同字节确定顺序。对于短缓冲区、相对于字边界的不同偏移以及剩余字节，使用逐字节比较。安装 `.text.memcmp` 节后，标准 Rust 链接器优先选择这些函数，而非来自 `compiler_builtins` 的弱版本。来自应用程序对象的强符号保持优先。

在机器测试中，比较64 KiB的相等缓冲区需要**65 585**条完成的客户机指令，而不是使用先前运行时的**458 790**或来自sysroot的弱`memcmp`。减少量为**85,7%**。`bcmp`以相同数量的指令通过相同的测试。[机器测试](../tools/llvm-dcpu32/tests/memcmp.s) · [C契约](https://www.open-std.org/jtc1/sc22/wg14/www/docs/n1570.pdf#page=383)

`llvm.frameaddress(0)` 返回帧指针 `R10`，当 `SP` 动态变化时它保持稳定。`llvm.returnaddress(0)` 即使在嵌套调用之后也返回输入值 `L`。对于大于零的深度，两个内建函数都返回空指针。ABI 未定义帧链。[LLVM 契约](https://llvm.org/docs/LangRef.html#llvm-frameaddress-intrinsic) · [机器测试](../tools/llvm-dcpu32/tests/machine/frame.ll)

对于与源代码关联的 CPU 性能分析，使用 `-C debuginfo=2` 构建所需的 Rust 对象，并向链接器 `dcpu32-ld` 传递参数 `--profile-symbols`。这些参数适用于可执行文件和共享库。链接器计算 DWARF 记录的最终地址，并将源代码行和内联调用存储在 `.dcpu.source` 节中。在 `.dcpu.unwind` 中，它写入用于计算帧地址以及从 DWARF CFI 恢复 L 和 R10 寄存器的规则。这两个节都保留在 ELF 文件中，位于可加载段之外。`--strip-debug` 保留函数名，`--strip-all` 剥离性能分析表。[构建表](../tools/dcpu32-rust/src/native_link/profile_debug.rs) · [客户机库示例](../os/tests/bpfprof-symbols.py)

对于密集的 `switch`，LLVM 可以用跳转表替换比较树。标准阈值为 32 个分支，超过后 LLVM 会考虑范围密度。如果 `default` 可达，LLVM 在读取前检查索引。范围内的空隙会导致 `default`。该表在只读节中包含 32 位块地址。加载 `LDW` 和跳转 `JALR ZERO` 在 `L` 中保留返回地址。函数属性 `"no-jump-tables"="true"` 禁用这些表。[LLVM 中的范围检查](https://raw.githubusercontent.com/llvm/llvm-project/llvmorg-23.1.6/llvm/lib/CodeGen/SelectionDAG/SelectionDAGBuilder.cpp) · [机器测试](../tools/llvm-dcpu32/tests/machine/check.py)

在 `-O2` 的机器测试中，一个包含空隙、负值和越界访问的 64 个位置的范围需要 441 377 条完成的客户机指令，而不是禁用表时的 486 433 条。整个测试运行的减少量为 9,26%。该检查还执行一个 64 位 `switch`，其键无效，但低字与有效键的低字匹配。

在 Lean 中，证明了范围检查、截断下所接受索引的保持、32 位读取的边界以及不写入返回地址的跳转。[证明与跟踪比较](../verification/README.zh-Hans.md#проверенные-свойства)

客户机Rust sysroot提供`i128`、`u128`与`f32`、`f64`之间的转换，以及两种格式的余数`%`。LLVM模块选择函数`compiler_builtins`。对于LLVM IR的单独链接，请传递来自`rustc --target dcpu32-unknown-none-elf --print target-libdir`返回目录的归档`libcompiler_builtins-*.rlib`，以及来自`runtime.s`的对象。通过Cargo的标准构建会自动链接它们。通过Rust `as`的转换会检查舍入到最近偶数以及在整数范围边界处的饱和。余数检查包括次正规值和零的符号。[Rust测试](../tools/llvm-dcpu32/tests/soft_float.rs) · [LLVM IR链接](../tools/llvm-dcpu32/tests/check.sh) · [Rust作为规则](https://doc.rust-lang.org/reference/expressions/operator-expr.html#numeric-cast)

<a id="перемещаемые-объекты"></a>

<a id="relocatable-objects"></a>

## 可重定位对象

静态链接器的输入格式为 ELFCLASS32、小端、System V、`ET_REL = 1`、`EM_NONE = 0`、`e_flags = 0x44430101`。对于地址，使用带有显式有符号加数的 `SHT_RELA` 记录。设 S 为符号地址，A 为加数，P 为正在修正的字的地址。

| 类型 | 编号 | 字段值 |
|---|---:|---|
| ABS32 | 1 | 完整 32 位 S + A |
| PC26 | 2 | 有符号 (S + A − P − 4) / 4 在低 26 位 |
| PC18 | 3 | 低 18 位中的相同内容 |
| HI22 | 4 | 用于 LUI 的 S + A 的高 22 位 |
| LO10 | 5 | 用于 ORI 的 S + A 的低 10 位 |

对于 PC18 和 PC26，LLVM 汇编器和链接器计算字节地址之差对 2³² 取模，并将其解释为有符号 32 位数。然后它们检查是否能被四整除以及以字为单位的偏移范围。溢出时，构建返回错误。指令编码的高位被保留。节被合并为页对齐的 RX、R 和 RW 段。链接器在其虚拟地址处遵守每个输入节的对齐，包括对带有 `#[repr(align(...))]` 的静态 Rust 对象大于一页的对齐。BSS 尾部占用进程内存，并通过 `p_memsz` 描述。局部符号属于其自己的对象，全局强定义覆盖弱定义，未定义的弱引用得到零。结果通过 DCPU32-ELF1 加载器的标准验证。[静态链接器](../tools/dcpu32-rust/src/native_link.rs)

链接器从 `.a` 归档和 Rust 库 `.rlib` 中提取所需对象，选择一个 COMDAT 组副本，并在 `--gc-sections` 处移除不可达节。该配置专为静态 ELF 设计。PIC、动态链接、TLS 重定位、异常展开和自动远跳转不在其范围内。

<a id="проверка"></a>

<a id="verification"></a>

## 验证

```sh
make -C tools/llvm-dcpu32 check
```

验证会构建Rust工具，比较两个汇编器的机器字，在`-O0`和`-O2`处执行LLVM代码与手写汇编器的组合，检查原子操作、普通和动态栈帧，然后运行Rust应用程序。Lean模块包含HI22/LO10和PC18/PC26公式的证明，以及修改字段之外位保持的证明。可以使用Lean 4.35.0上的命令`(cd verification && lake build Dcpu)`检查它们。可执行测试检查C++和Rust实现。[后端测试](../tools/llvm-dcpu32/tests) · [Lean验证](../verification/README.zh-Hans.md)
