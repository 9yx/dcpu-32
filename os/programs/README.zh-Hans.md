[English](README.md) · [Русский](README.ru.md) · 简体中文 · [日本語](README.ja.md)

<a id="пользовательские-программы"></a>

<a id="user-programs"></a>

# 用户程序

从项目根目录，使用与[构建微内核](../README.zh-Hans.md)相同的环境运行 `make -C os shell`。在 shell 提示符下，运行

```text
cd /bin
ls -F
pwd >/tmp/location
cat /tmp/location
unlink /tmp/location
cat sh | wc -c
exit
```

第一条命令 `cat` 打印保存的路径 `/bin`，管道打印 shell ELF 的字节大小。`make -C os shell-image` 使用共享磁盘 `target/os/shell.ustar` 构建镜像 `target/os/shell-9p.bin` 和 `target/os/shell.bin`。标准命令 `shell` 加载第一个镜像，`shell-direct` 启动第二个。磁盘在 `/bin` 中包含 `sh`、`ls`、`find`、`df`、`du`、`cksum`、`cmp`、`realpath`、`readlink`、`cat`、`dd`、`gencat`、`expr`、`paste`、`comm`、`join`、`tr`、`od`、`strings`、`nl`、`split`、`fold`、`expand`、`unexpand`、`echo`、`pwd`、`true`、`false`、`sync`、`tee`、`head`、`tail`、`cut`、`sort`、`tsort`、`uniq`、`basename`、`dirname`、`printf`、`test`、`[`、`wc`、`link`、`unlink`、`touch`、`chmod`、`chown`、`chgrp`、`mkdir`、`rmdir`、`ln`、`rm`、`cp`、`mv`、`printf`、`mkfifo`、`date`、`time`、`timeout`、`sleep`、`kill`、`env`、`xargs`、`nice`、`renice`、`id`、`ps`、`getconf`、`pathchk`、`uname`、`tty` 和 `stty`。

<a id="узлы-устройств"></a>

<a id="device-nodes"></a>

## 设备节点

`ls -l /dev/null /dev/urandom` 以 `major,minor` 格式显示字符或块设备号，代替大小。输出从 `stat` 获取类型和编号。[ls 代码](src/bin/ls.rs) · [客户机检查](../tests/ls.py)

<a id="место-на-томах"></a>

<a id="space-on-volumes"></a>

## 卷上的空间

`df [-k] [-P|-t] [file...]` 打印可用空间和可用 inode 数。无操作数时，该实用程序列出所有可用挂载点。每个操作数选择拥有指定路径的卷。默认情况下，空间以 512 字节的块为单位测量，`-k` 选择 1024 字节。`-P` 打印可移植的 POSIX 表，`-t` 将总容量添加到常规表。挂载点也用作第一列中的卷名。[代码](src/bin/df.rs) · [客户机检查](../tests/df.py)

`du [-a|-s] [-kx] [-H|-L] [file...]` 对树上的已分配块求和。无操作数时，它从当前目录开始。它通常打印目录和每个操作数的总计。`-a` 添加文件，`-s` 仅保留每个操作数的总计。`-k` 选择 1024 字节的块而不是 512，`-x` 将遍历限制在单个卷。`-H` 解引用命令行中的符号链接，`-L` 还解引用树内的符号链接。每个对象每次运行只计数一次，包括重复和重叠的操作数。`du` 通过卷号和 inode 对区分对象。[代码](src/bin/du.rs) · [客户机检查](../tests/du.py)

`cksum [file...]` 通过 POSIX 打印十进制 CRC 和、字节大小以及每个文件的名称。无操作数以及操作数为 `-` 时，它读取标准输入并打印和与大小。文件和管道以固定大小的块读取。[代码](src/bin/cksum.rs) · [客户机检查](../tests/cksum.py)

`make` 根据显式规则构建目标。它默认读取 `makefile` 或 `Makefile`，支持多个 `-f` 文件，并通过 POSIX 检查依赖项的修改时间。配方由客户机 shell 执行。使用 `make -n target` 打印配方，使用 `make -q target` 检查是否需要更新。对于 `.c.o` 等后缀规则，`.SUFFIXES` 决定源文件的查找顺序。`include` 展开路径中的宏，以工作目录为基准读取文件，并可依据已经读取的规则更新该文件。`-include` 允许文件不存在。`lib.a(member.o)` 之类的归档目标使用成员头中的时间戳，精度为一秒。`$@` 展开为归档文件名，`$%` 展开为成员名。归档成员的后缀规则中，`$^` 和 `$?` 展开为推导得出的源文件名。`make -t` 可更新时间已经存在的成员。默认逐个执行任务。`make -j N` 并行执行最多 N 个独立的配方，上限为 17。使用 `$(MAKE)` 或 `+` 前缀的递归配方共享任务池。`.WAIT` 指定各组依赖的执行顺序，`.NOTPARALLEL` 启用串行构建。中断时，`make` 会删除已修改但未完成的文件或单个归档成员，并保留目录以及受 `.PRECIOUS` 或 `.PHONY` 保护的目标。 命令行宏赋值支持 `=`、`::=` 和 `:::=`。递归构建通过 `MAKEFLAGS` 继承宏的值和展开方式。 makefile 中的 `!=` 赋值在解析时执行 shell 命令，并将处理后的标准输出保存为延迟展开的宏值。 默认的 `CURDIR` 为工作目录的物理路径。包含斜杠的相对 `$(MAKE)` 路径会转换成绝对路径，以供递归构建使用。 宏名称可由其他宏计算得到，宏替换支持后缀和 `%` 模式。 `.DEFAULT` 为没有显式规则或推导规则的缺失目标提供配方。依赖列表为空的 `.IGNORE` 和 `.SILENT` 适用于整个构建。 `MAKEFLAGS` 传递当前的错误处理策略和显式宏赋值，包括 `CURDIR`。`-f` 和 `-p` 仅适用于当前调用。 更新依赖项后，`make` 会根据实际修改时间判断是否需要重建目标。 配方中的转义换行会传给 shell，包括分号后的命令。续行开头的第一个制表符会被删除。 未指定目标时，按 makefile 的读取顺序选择第一个普通目标，名称也可以是 `.stamp`。[入口](src/bin/make.rs) · [规则解析器](src/bin/make/description.rs) · [客户机检查](../tests/make.py)

XSI makefile 中的 `.SCCS_GET` 可以在同级的 `SCCS/s.源文件` 存在时恢复缺失或过时的源文件。工作副本上的任意写权限位都会阻止替换。内置配方会调用客户机的 `sccs` 命令，也可以在 makefile 中提供自定义配方。未指定 `-f` 且普通 makefile 不存在时，`make` 依次查找 `s.makefile`、`SCCS/s.makefile`、`s.Makefile` 和 `SCCS/s.Makefile`，并从 `sccs get -s -p` 的输出读取所选版本。

`sccs -d 根目录 -p 目录 命令 ...` 指定项目根目录以及历史目录。省略 `-d` 时使用 `PROJECTDIR`。`edit` 签出可编辑的工作副本，`print` 等同于 `prs`，`what` 查找工作文件中的标识字符串。

`sccs get [-bekps] [-r sid] [-i list] [-x list] 文件...` 从 SCCS v4 历史中提取文本或二进制修订版。`-p` 写入标准输出，`-s` 省略修订标识，`-k` 保留关键字原文。未指定 `-p` 时，工作文件默认只读；使用 `-k` 或 `-e` 时所有者可写。提取时遵循历史中的增量包含、排除和忽略记录。UU 编码的修订版按原字节恢复。目前未支持 SCCS v6 格式。[命令](src/bin/sccs.rs) · 目前支持展开 `I R L B S M Y Q Z W` 关键字。 使用 `-i 列表` 或 `-x 列表` 显式包含或排除增量。列表接受完整 SID 和包含两端的祖先范围，各项以逗号分隔。 [历史解码器](src/bin/sccs/history.rs) · [客户机测试](../tests/make.py)

`sccs get -e` 在 p 文件中预留下一 SID，生成所有者可写的副本并保留关键字原文。不同基础修订可以同时签出。使用 `admin -fj` 创建历史可允许同一基础修订的多个签出。显式指定 `s.` 路径时，工作文件位于当前目录。多个签出匹配时可用 `delta -r` 或 `unget -r` 选择待处理的 SID。

`sccs create 文件...` 从现有工作文件创建 SCCS v4 历史。原文件保存为 `,文件`，初始修订以展开关键字的只读工作副本安装。该命令接受 `admin` 的初始化选项。

`sccs admin -i[源文件] [-r SID] [-b] [-fb] [-fj] [-t描述] [-y注释] 历史文件` 创建包含初始修订版的 SCCS v4 历史。如果省略紧跟 `-i` 的文件名，则读取标准输入。`sccs admin -n 历史文件...` 创建空的初始修订版。现有历史文件受到保护。

初始 SID 可以只指定发行号（`-r3` 表示 `3.1`），也可以指定发行号和级别（`-r3.2`）。分支部分可以显式指定为零，生成的 SID 会省略这些零。`sccs admin -n -` 从标准输入逐行读取新的 `s.` 路径。

`sccs admin [-a 登录名] [-e 登录名] [-f 标志] [-d 标志] [-t[描述]] 历史文件...` 更新 v4 元数据并保留修订版。登录名或数字组 ID 前的 `!` 表示禁止编辑。单独使用 `-t` 会删除描述。支持的标志有 `b`、`c`、`d`、`f`、`i`、`j`、`l`、`m`、`n`、`q`、`t` 和 `v`。`-dl1,2` 解锁指定发行版，`-dla` 清除锁定列表。

`-fi` 要求导入的源文件、新增量和普通检出的内容包含 SCCS 标识关键字。紧跟的值（例如 `'-fibuild %I%'`）要求在关键字展开前匹配该字面文本。可以用 `get -k` 或 `edit` 取出旧修订进行修复。`-di` 取消该要求。

`-fn` 为每个没有有效主线修订的跳过发行版创建 `.1` 修订。这些修订保留检出基线的内容，并可作为分支起点。如果缺失发行版已被预约，应先提交或取消该预约。`-dn` 禁用空增量。

`sccs delta [-nps] [-g list] [-m list] [-r sid] [-y注释] 历史文件...` 提交待处理的签出。它将修改过的行写入 SCCS v4 历史，保留先前的修订版，并在未指定 `-n` 时删除工作文件。 `-p` 输出普通逐行差异。`-sp` 仅输出差异，省略操作摘要。`-g 列表` 记录提取新修订版时需要忽略的 SID。

`delta` 接受历史目录，也可以用唯一的 `-` 操作数从标准输入读取路径。列表模式必须提供 `-y`，启用 MR 的历史还需要 `-m`。`-r` 接受新 SID，或者能唯一确定当前用户检出记录的发行号或分支前缀。

发布增量前收到 `SIGINT` 会释放锁，保留检出记录以便重试。发布已经开始时，命令会先完成历史文件和检出记录更新，再处理信号。

`admin -fv[程序] -m 列表` 在创建历史时启用修改请求。`delta -m 列表` 将请求编号写入新的增量。发布历史之前，配置的验证程序会接收工作文件名、`admin -ft类型` 指定的模块类型和请求编号。

`sccs val [-s] [-m 名称] [-r SID] [-y 类型] 文件...` 检查 SCCS v4 历史并返回 POSIX 退出状态位掩码。`sccs val -` 将标准输入的每一行作为一组参数读取。`sccs admin -h` 检查历史结构和校验和。`sccs admin -z` 重新计算校验和，且仅在验证通过后保存更改。

`sccs delget` 提交修改并默认取出只读工作副本。`sccs deledit` 提交修改、保留工作副本并预约下一次编辑。只要有提交失败，两条命令都会跳过取出阶段。

`sccs get` 接受历史文件目录。唯一操作数为 `-` 时，从标准输入读取历史路径。两种模式都跳过无关或不可读的文件。批量报告列出文件名、SID 和行数。使用 `-p` 时，报告写入标准错误，修订内容写入标准输出。

只指定发行号时，`sccs get -r3` 读取发行版 3 或最近的更早发行版。SID 包含级别或分支时，必须有匹配的修订。使用 `-t` 时，在选中的发行版和 SID 前缀内选择最后创建的增量。

`sccs get -m` 在每行前加上插入该行的增量 SID。`-n` 添加模块名。两者同时使用时模块名在前，字段以制表符分隔。`-k` 保留行中未展开的关键字。

`%F%` 和 `%P%` 展开为历史文件名和绝对路径，`%C%` 展开为从 1 开始的输出行号。`%D%`、`%H%` 和 `%T%` 使用客户机时钟和 `TZ`。`%E%`、`%G%` 和 `%U%` 表示最近应用的增量的日期和时间。`%A%` 展开为 SCCS 标识字符串。

`sccs prs [-a] [-d 格式] [-e|-l] [-r[SID] | -c 日期] 文件...` 输出 SCCS v4 元数据、注释、变更请求编号和修订内容。`-a` 包含已删除的增量。`-e/-l` 按 SID 或日期选择范围，并包含指定边界。

`sccs rmdel -r SID 文件...` 删除未签出且没有其他有效修订依赖的分支末端修订。其他修订得到保留，已删除的 SID 可以重用。增量作者、历史文件所有者或其目录所有者可以执行删除。

`sccs fix -r SID file...` 删除可移除的末端增量，将其内容保存在可写的工作副本中，并保留未展开的关键字。该命令基于剩余的默认修订建立编辑预约。如果没有有效修订，则仅保留工作副本。

`sccs info` 列出正在编辑的签出，`sccs tell` 对每个已签出的文件名只输出一次。`sccs check` 在找到匹配签出时返回 1。`-b` 仅选择主干修订，`-u 用户` 选择指定用户，`-U` 选择当前用户。

`sccs diffs 文件...` 将工作副本与 SCCS v4 修订比较，并保留标识关键字原文。可以用 `-r SID`、`-c 日期`、`-t`、`-i` 和 `-x` 选择比较基准。比较成功时即使有差异也返回 0。

`sccs clean [-b] [目录]` 删除内容与 SCCS 中已保存修订完全相同的普通工作文件。它保留本地修改并遵守签出记录。`-b` 忽略分支签出。

`sccs unedit 文件...` 取消当前用户的签出，并恢复展开关键字的只读工作副本。成功时会丢弃本地更改。恢复工作副本失败时会恢复签出记录。

`sccs sact 文件...` 列出待提交的签出。`sccs unget [-ns] [-r sid] 文件...` 取消调用者自己的签出。使用 `-n` 保留编辑文件。这两个命令都接受目录参数，也可以用 `-` 从标准输入读取历史路径列表。

`cmp [-l|-s] file1 file2` 比较两个文件，或者如果其中一个操作数是 `-`，则比较文件和标准输入。默认情况下，它打印第一个差异的位置，从 1 开始计数字节和行。`-l` 以八进制形式列出不同的字节对。`-s` 抑制输出。返回码在匹配时为 0，在差异时为 1，在错误时为 2。[代码](src/bin/cmp.rs) · [客户机检查](../tests/cmp.py)

`realpath [-E|-e] file` 在解引用符号链接后打印绝对路径。默认情况下以及使用 `-e` 时，路径必须存在。`-E` 允许缺少最后一个组件，包括悬空符号链接的目标，前提是所有中间目录都存在。同时指定时，最后一个标志生效。[代码](src/bin/realpath.rs) · [客户机检查](../tests/realpath.py)

`readlink [-n] file` 打印符号链接目标的字节。目标可以不存在。默认情况下，在其后打印换行符，`-n` 将其移除。[代码](src/bin/readlink.rs) · [客户机检查](../tests/readlink.py)

<a id="просмотр-каталогов"></a>

<a id="directory-listing"></a>

## 目录列表

`ls [-1ACFHLRSacdfgiklmnopqrstux] [file...]` 默认每行打印一个名称。无操作数时，它列出当前目录。名称按 `LC_COLLATE` 排序，排序权重相同的名称按字节顺序比较。`-a` 包括所有隐藏条目，`-A` 跳过 `.` 和 `..`，`-d` 将目录显示为操作数，`-R` 递归遍历目录并进行循环检测。`-H` 跟随命令行中的符号链接，`-L` 还跟随目录内的符号链接。`-F` 添加类型字符，`-p` 标记目录。`-f` 保留条目顺序，`-S` 按大小排序，`-t` 按时间排序，`-c` 和 `-u` 选择另一个时间字段，`-r` 反转顺序。`-i` 打印 inode 号，`-q` 按 `LC_CTYPE` 将不可打印字符替换为 `?`。终端输出默认启用此替换。分栏和逗号分隔输出按显示宽度排版。

`-C` 从上到下填充列，`-x` 从左到右填充，`-m` 用逗号分隔名称并换行到行宽。对于这些模式，宽度由 `COLUMNS` 设置，然后使用终端宽度，如果未知，则使用 80 个位置。`-1` 每行保留一个名称。`-l` 添加权限、链接数、所有者、组、大小以及按 `LC_TIME` 和 `TZ` 格式化的日期。`-n` 显示数字 UID/GID，`-g` 隐藏所有者字段，`-o` 隐藏组字段。`-s` 为每个文件添加已分配块数，并为目录添加 `total` 行。块以 512 字节为单位计数，使用 `-k` 时——以 1024 字节向上取整。[入口点](src/bin/ls.rs) · [排序和输出规则](src/listing.rs) · [客户机检查](../tests/ls.py) · [`ls` 规范](https://man7.org/linux/man-pages/man1/ls.1p.html)

<a id="поиск-файлов"></a>

<a id="file-search"></a>

## 文件搜索

`-perm` 接受数字或符号模式。符号模式根据 `chmod` 的规则从零模式构建。如果省略访问类，`umask` 排除相应位。例如，`find /tmp -type f -perm '-a+r'` 在任意掩码下检查所有者、组和其他人的读访问权限。[POSIX.1-2024 中的变更](https://www.austingroupbugs.net/view.php?id=1392)

`find /tmp -type f -name '*.txt'` 遍历树并打印匹配路径。`-name`、`-iname` 和 `-path` 的模式遵循 `LC_CTYPE` 和 `LC_COLLATE`。条件通过 `!`、`-a`、`-o` 和括号组合。`-prune` 跳过子树，包括没有读权限的起始目录（如果其元数据可用）。`-depth` 更改访问顺序并禁用 `-prune`，而 `-mount` 和 `-xdev` 限制设备之间的下降。`-H` 解引用起始路径列表中的符号链接，`-L` 还在遍历期间解引用符号链接。检测到循环时，命令报告路径并以非零状态终止搜索。

`-print0` 用空字节分隔结果。`-exec utility {} ';'` 为每个匹配运行命令，形式 `-exec utility {} +` 在 `ARG_MAX` 内收集路径组，`-ok` 从标准输入读取完整一行，并用 `LC_MESSAGES` 中的 `yesexpr` 确认。操作数限于客户机 `PATH_MAX`。遍历后代时，`find` 将完整路径存储在增长缓冲区中以供输出，并通过 `openat` 逐组件打开长路径目录。这种遍历可能需要第二个文件描述符。`find -L` 从包含符号链接的目录解析后代的相对符号链接。绝对符号链接从命名空间的根开始。原始操作数经过正常路径解析。[入口点](src/bin/find.rs) · [表达式解析](src/bin/find/expression.rs) · [端到端检查](../tests/find.py) · [POSIX find](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/find.html)

<a id="что-поддерживает-оболочка"></a>

<a id="what-the-shell-supports"></a>

## shell 支持的内容

引号 `$'…'` 在 C 语言环境中解码转义序列。例如，`$'two\twords'` 产生一个带制表符的单个参数，`$'\x2a'` 产生字面量 `*`。支持八进制和十六进制字节、`\cX` 以及标准控制序列。由转义序列产生的空字节会连同直到闭合引号的剩余部分一起被丢弃。这样的 here-document 分隔符禁用内容扩展。[POSIX.1-2024, §2.2.4](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_02_04)

在交互式 shell 中，`PS1` 设置主提示符，`PS2` 设置继续未完成命令的提示符。例如，`PS1='[$PWD:$?] '` 显示当前目录和上一条命令的状态。shell 在将提示符打印到 stderr 之前展开参数。发生展开错误时（包括尝试命令替换），它显示原始提示符文本。

启动时，如果标准输入是 FIFO 管道或终端，`sh` 清除标准输入上的 `O_NONBLOCK` 标志。对于共享同一打开文件描述的进程，保留阻塞读取模式。

调用 `sh - файл аргумент` 从文件读取命令，并将参数作为 `$1` 传递给它。例如，`sh - -local` 从当前目录运行名为 `-local` 的脚本。标准输入仍可供脚本内的 `read` 命令使用。`sh -s` 从标准输入读取命令。没有位置参数时，如果 stdin 和 stderr 连接到终端，则以交互方式启动。`sh -s -i` 即使输入被重定向也启用交互模式。

在交互式启动时，shell 在第一条用户命令之前展开 `ENV` 并执行指定的绝对路径。例如，`ENV='${HOME}/.shrc' sh -i` 读取没有执行权限的文件。文件中设置的变量和函数保留在当前 shell 中。`-i` 可以与 `-s` 或 `-c` 组合。空路径和相对路径被跳过。如果实际和有效 UID 或 GID 不同，shell 甚至跳过 `ENV` 的展开。[实现](src/shell/run/source.rs) · [客户机检查](../tests/command.py)

交互式 shell 默认忽略 `SIGQUIT` 和 `SIGTERM`。启动的程序接收这些信号的正常动作。如果 shell 启动时某个信号已被忽略，或通过 `trap ''` 显式禁用，则该忽略会传递给子程序并在 `exec` 期间保留。

没有提示符的交互式启动（例如 `sh -ic 'команда'`）默认接受 `SIGINT` 并继续执行。`trap - INT` 恢复此动作。子程序接收 `SIGINT` 的正常动作，除非 shell 通过 `trap '' INT` 显式禁用了该信号。

`sh -n сценарий` 检查语法而不执行命令、替换或重定向。对于字符串使用 `sh -n -c 'команды'`，对于标准输入使用 `sh -n -s`。选项名称为 `noexec`。交互式 shell 继续执行命令。

- `sh` 读取 stdin，`sh file` 从磁盘读取脚本，`sh -c 'команда'` 接受命令文本作为参数。
- 一行可以包含多个命令或管道。支持 `|`、空格和制表符、单引号和双引号、反斜杠转义以及注释。
- 命令通过 `PATH` 搜索，包含 `/` 的名称用作路径。如果 `PATH` 不存在，则使用 `/bin`。对于格式未知的可执行文件，shell 加载 `/bin/sh` 并将脚本路径传递给它。`$?` 包含最后一条命令或管道的状态。内置命令包括 `:`、`exit [статус]`、`cd`、`pwd`、`jobs`、`fg`、`bg`、`wait` 和 `set`。
- `command utility [argument...]` 绕过同名 shell 函数运行内置或外部命令。`command -p` 从 `getconf PATH` 沿标准路径搜索外部实用程序。`command -v` 打印找到的名称或绝对路径，`-V` 添加命令类型。[代码](src/shell/run/command.rs) · [客户机检查](../tests/command.py)
- `type name...` 显示当前 shell 将如何解析每个名称。例如，`type if pwd printf` 显示关键字、内置命令和可执行文件路径。如果名称不存在，`type` 报告错误，检查剩余名称，并返回非零状态。[POSIX.1-2024 type](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/type.html)
- `hash utility...` 记住当前 shell 最多 16 个外部命令路径。`hash` 打印保存的路径，`hash -r` 清除表。赋值 `PATH` 会清除它，即使重新赋值先前的值。如果通过保存的路径启动失败，shell 通过 `PATH` 再次搜索命令。[POSIX.1-2024 hash](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/hash.html) · [客户机检查](../tests/command.py)
- `cd` 无操作数时使用 `HOME`，通过 `CDPATH` 搜索相对目录，并通过 `cd -` 返回上一个目录。默认情况下以及使用 `cd -L` 时，shell 在 `PWD` 中保留逻辑目录名。通过符号链接移动后，`cd ..` 上升到链接名的父目录。模式 `cd -P` 执行物理遍历并保留来自 `getcwd` 的路径。启动的程序继承工作目录并接收 `PWD`，如果存在上一个目录，还接收 `OLDPWD`。子进程 `sh` 如果继承的逻辑 `PWD` 指向当前目录，则保留它。在管道中，`cd` 仅更改其自身阶段目录。[命令实现](src/shell/directory.rs)
- 内置命令 `pwd` 和可执行文件 `/bin/pwd` 默认使用模式 `-L`。如果设备号和 inode 与当前目录匹配，它会打印绝对 `PWD`，而不包含 `.` 和 `..` 组件。使用无效的 `PWD` 且在模式 `-P` 下，该命令通过 `getcwd` 获取物理路径。选项 `-L` 和 `-P` 中的最后一个决定模式。[pwd 实现](src/pwd.rs)
- `umask 027` 为当前 shell 及其未来的子进程设置文件创建掩码。`umask` 以八进制数字打印它，`umask -S` 打印允许的位，例如 `u=rwx,g=rx,o=`。打印时，shell 通过一次 IPC 调用从 POSIX 服务请求该掩码，并保存有效的文件创建权限。两种格式都可以传回给 `umask`。在子 shell 中调用只改变其自身的掩码。[umask 实现](src/shell/umask.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/umask.html)
- `ulimit -f 4` 以 512 字节的 4 块为单位设置软和硬文件大小限制。没有值时，`ulimit` 打印软文件大小限制。标志 `-S` 或 `-H` 选择一个限制，`unlimited` 表示无限制。`-n` 选择描述符数量，`-t` — CPU 时间（秒），`-v` — 地址空间（KiB）。`-a` 打印所有可用资源。更改在当前 shell 中生效，并由其子进程继承。[ulimit 实现](src/shell/ulimit.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/ulimit.html)
- 配置文件限制为六个阶段、64 个参数、每个管道 32 个重定向、每条汇编后的命令 1024 字节。规范模式下的终端将一行限制为 255 字节数据。支持替换 `$?` 和 `$!`。
- 带有控制终端的交互式 shell 在单独的前台组中运行每个外部命令或管道。`Ctrl+C` 中断整个管道。shell 收回终端并显示下一个提示符。来自 `SIGINT` 的阶段的退出码等于 130。
- 按 `Ctrl+Z` 向管道发送 `SIGTSTP`。当所有活动阶段都停止时，`sh` 收回终端、恢复其模式并显示作业号。`jobs` 列出作业，`jobs -l` 添加 PGID，`jobs -p` 仅打印 PGID。`fg %1` 将作业 #1 带到前台。不带操作数的 `fg` 选择当前作业。在 `SIGCONT` 之前，shell 恢复作业保存的模式。从 `SIGTSTP` 停止后，`$?` 的值等于 147。完成后，`fg` 返回管道的最终状态。

- 在 `|`、`&&`、`||` 之后以及未闭合的引号内，命令可以在下一行继续。行末的活动反斜杠连同换行一起被移除，而引号内的常规换行则保留在参数中。默认的交互式续行提示符是 `> `。当设置了 `PS2` 时，shell 使用来自环境的其文本。Ctrl+C 取消正在汇编的整个命令。
- `;` 分隔顺序命令。在 `&&` 链中，下一部分在零码时执行，而在 `||` 链中 — 在非零码时执行。这些运算符具有相同的优先级，并在管道汇编完成后从左到右求值。shell 在启动前检查整行的语法，并且只在已执行的部分中执行替换。如果前台被停止，shell 保留当前管道并丢弃该行的其余部分。
- `&` 异步运行前面的管道或整个 `&&`/`||` 链。该链有自己的 shell 进程和一个作业号。在交互模式下，`sh` 保留终端、打印作业号和关联的 PID。对于单个管道，这是最后一个阶段的 PID；对于链 — 是子 shell 的 PID。`$!` 包含通过 `&` 或通过 `bg` 继续的上次启动的关联 PID。`bg %1` 在后台继续该作业，不带参数的 `bg` 选择最后停止的作业。当从控制终端读取时，后台组再次通过 `SIGTTIN` 被停止。shell 在下一个提示符之前报告停止或完成。
- 在没有作业控制的脚本中，异步管道接收一个单独的 EOF 描述符而不是 stdin。为此使用一个写端已关闭的管道。显式的 stdin 重定向应用在此赋值之上。带 `&` 的内置命令在子进程中运行，并在启动后立即将控制权返回给 shell。

- `trap 'echo done' EXIT` 在退出 shell 之前执行一个动作。对于信号，你可以设置一个动作、通过 `trap - USR1` 重置它，或通过 `trap '' USR1` 忽略该信号。`trap -p USR1` 的输出可以反馈给 `eval`。处理程序在执行后保留 `$?`。shell 将处理程序推迟到前台命令结束时，内置命令 `wait` 在执行它之前返回中断状态。[代码](src/shell/run/traps.rs) · [客户机检查](../tests/trap.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#trap)

- `wait "$!"` 按关联 PID 返回后台启动的状态。启用 `pipefail` 时，它等待管道的所有阶段。`wait %1` 等待作业 #1 的所有阶段并返回其最终状态。有多个参数时，结果由最后一个决定。未知 PID 产生 127。不带参数的 `wait` 等待已知作业、返回 0 并释放其保存的状态。shell 按 PID 最多存储 25 个已收集的状态，包括在 `Done` 通知之后。Ctrl+C 以代码 130 中断交互式等待，并允许重复它。[wait 实现](src/shell/wait.rs)

`cat [-u] [file ...]` 将文件复制到 stdout。没有文件或使用操作数 `-` 时，读取 stdin。`wc [-c|-m] [-lw] [file ...]` 统计字节、字符、换行和单词。字符解码和空白判定遵循 `LC_CTYPE`，每个无法解码的字节计为一个非空白字符。没有参数时，它打印换行、单词和字节的数量。没有 LF 的未完成行不会增加行数。 [POSIX wc](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/wc.html)

`iconv -f WINDOWS-1251 -t UTF-8 /data > /tmp/utf8` 转换文件并将结果写入 stdout。操作数 `-` 或没有文件时选择 stdin。`iconv -l` 列出可用的名称和别名 UTF-8、UTF-16、UTF-32、UTF-16LE、UTF-16BE、UTF-32LE、UTF-32BE、ISO-8859-1、ASCII、Windows-1251、KOI8-R、CP866 和 ISO-8859-5。如果只指定一种编码，另一种则取自区域设置。 `UTF-16` 和 `UTF-32` 输入按开头的字节顺序标记（BOM）确定字节序，无标记时使用大端序。输出采用大端序，每个非空的文件转换结果写入一个标记。明确指定 LE 或 BE 时，U+FEFF 作为字符保留。

`localedef -i locale.src -f UTF-8 /tmp/example` 在单个源中接受 `LC_CTYPE`、`LC_MESSAGES`、`LC_NUMERIC`、`LC_MONETARY`、`LC_TIME` 和 `LC_COLLATE` 节，顺序任意。每个类别可以出现一次。任何节中出现解析或编译错误时，安装不会开始。每个完成的条目被原子地替换，因此安装期间的文件系统错误可能会留下一些新条目。没有 `-i` 时，从 stdin 读取源。支持带引号的字符串、Unicode 名称 `<Uxxxx>` 和 `copy "C"`。`-f` 接受内置编码的名称，默认是 UTF-8。[入口点](src/bin/localedef.rs) · [区域设置加载](../user/README.zh-Hans.md#локали-и-кодировки)

`copy "名称"` 从指定的区域设置源文件读取当前类别，并使用选定的 charmap 编译。对 `I18NPATH` 中的每个非空目录，先搜索其 `locales/` 子目录，再搜索该目录本身，最后搜索 `/usr/share/i18n/locales`。引用的源文件也可以使用 `copy`。libc 通过 `LOCPATH` 加载编译后的数据。 找不到源文件时，`copy` 也通过 `LOCPATH` 查找已安装的数据。已安装的 `LC_MESSAGES`、`LC_NUMERIC`、`LC_MONETARY` 和 `LC_TIME` 支持无损转码。当表中所有字符都可表示时，已编译的 `LC_CTYPE` 可以复制到另一种 charmap。指定 charmap 的字符宽度会替换原宽度表。只要已定义的字符仍可表示，已编译的 `LC_COLLATE` 就可以复制到另一种 charmap。区间、多字符元素和权重展开保留原始排序。按字节排序的区域设置使用所选 charmap 的字节。包含非 ASCII 文本但没有内置编码信息的旧记录使用同一区域设置目录中的 `LC_CTYPE`。 `localedef` 会在新的 `LC_MESSAGES`、`LC_NUMERIC` 和 `LC_MONETARY` 记录中保存所选编码，因而可以单独复制已安装的类别。旧记录仍可读取。

`localedef -f ./charmap -i locale.src /tmp/example` 从文件读取符号名称表。在头部，`<code_set_name>` 指定内置编码，在 `CHARMAP` 内部，形式为 `<cyrillic-de> /xe4` 的条目将名称与单个字符关联。对于此条目，设置 `<escape_char> /` 和 CP1251 编码，然后在源字符串中使用 `<cyrillic-de>`。字节可以用十六进制、十进制或八进制形式指定。范围 `<upper009>...<upper011>` 保留十进制后缀的宽度。也支持带十六进制后缀的两点形式，例如 `<U202E>..<U202F>`。初始编码值对每个后续名称递增一。如果存在 `WIDTH` 或 `WIDTH_DEFAULT`，编译器还保存带宽度的 `LC_CTYPE`。`WIDTH` 接受表中的名称或指定表中编码值范围的一对名称。默认宽度为一列。如果存在 `LC_CTYPE` 节，宽度表连同其类别一起保存。没有这样的节时，使用所选编码的内置类别。[charmap 格式](https://man7.org/linux/man-pages/man5/charmap.5.html)

在 `LC_CTYPE` 节中，你可以定义标准字符类别。例如，CP1251 源中的 `upper <U0410>;...;<U0412>` 将 А、Б 和 В 添加到大写字母类别。这些类别用于字节和宽字符 libc 函数。编译器保存必需的 POSIX 组并检查不兼容的成员关系。`copy "C"` 使用可移植类别和 C 大小写规则。`toupper` 和 `tolower` 接受形式为 `(<U0430>,<U0410>)` 的对。如果缺少 `toupper`，则使用 ASCII 对。如果缺少 `tolower`，则构建反向表。如果一个大写字母有多个小写对应，反向表选择 Unicode 编号最高的小写字母。对于命名类别，声明 `charclass "CyrTest"` 并用字符串 `CyrTest <U0410>;...;<U0412>` 设置字符。没有列表的声明使类别保持为空。名称由 1–14 个拉丁字母和数字组成，并以字母开头。`grep`、`sh` 和 `tr` 在启动时选择 `LC_CTYPE` 并接受这些类别用于单字节字符。用户定义的编码尚不可用。

`locale` 显示 `LANG`、`LC_*` 的值以及默认所选类别的有效设置。`locale -ck LC_NUMERIC` 打印数值 libc 设置，`locale charmap` — 当前区域设置的编码。`locale -m` 列出内置配置文件 `LC_CTYPE` 的编码，包括 ASCII、ISO‑8859‑1 和 UTF‑8。翻译目录名称可以通过 `LC_MESSAGES` 选择。`LC_TIME=ru_RU.UTF-8 date +%B` 显示月份的俄语名称。[入口点](src/bin/locale.rs) · [关键字](src/bin/locale/keywords.rs) · [客户机检查](../tests/locale-command.py) · [POSIX.1-2024 区域设置](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/locale.html)

`locale -a` 按字节顺序列出内置名称以及 `LOCPATH` 和 `/usr/lib/locale` 中至少有一个可用类别的区域设置，每个名称只显示一次。

默认情况下，无效或无法表示的字符被替换为 `?`，而 `-c` 跳过它们。`-s` 禁用字符错误消息。出现此类错误时，所有模式返回状态 1。跳过的 `-f` 或 `-t` 按该顺序使用由 `LC_ALL`、`LC_CTYPE` 和 `LANG` 选择的编码。该实用程序按块读取数据，并在同一文件的读取之间保留不完整的字符。[入口点](src/bin/iconv.rs) · [通用转换器](../user/src/encoding/conversion.rs) · [客户机检查](../tests/iconv.py) · [POSIX iconv](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/iconv.html)

`cut -d : -f 1,6 /etc/passwd`输出用户名和主目录。`-f`用指定分隔符或默认制表符选择字段。不含分隔符的行完整保留，使用`-s`时则跳过。`-b` 选择字节，`-c` 根据 `LC_CTYPE` 选择字符。`-b list -n` 在字符的最后一个字节被选中时输出整个字符。`-d` 接受单个字符，包括多字节字符。位置从 1 开始。范围可按任意顺序指定，输出按输入顺序且不重复。无文件且带操作数`-`时，命令读取标准输入。[入口点](src/bin/cut.rs) · [范围选择](src/cut.rs) · [客户机检查](../tests/cut.py) · [cut 规范](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/cut.html)

在客户机 shell 中，`sort -t : -k 3,3n /etc/passwd` 按数字 UID 对记录排序。`-t` 可使用 `LC_CTYPE` 中的单个字符作为分隔符，包括多字节字符。 `sort -m` 合并已排序的输入，`-c` 检查顺序，`-C` 执行相同的检查但不报告违规。`-u` 为每个键保留一行。`-o` 可以指向输入文件或其硬链接。对于普通文本比较，`LC_COLLATE=ru_RU.UTF-8 sort words` 使用俄语顺序。区域设置由 `LC_ALL`、`LC_COLLATE` 和 `LANG` 选择。编译后的顺序可以用 `LOCPATH=/tmp LC_COLLATE=example sort words` 命令选择。`-k` 位置按 `LC_CTYPE` 中的字符计数。默认字段分隔符、`-b` 和 `-n` 的开头空白使用该区域设置的空白字符类。`-d`、`-f` 和 `-i` 按 `LC_CTYPE` 的字符类和大小写映射生成键，并按 `LC_COLLATE` 比较。数值比较使用 `LC_NUMERIC` 的小数点和千位分隔符，并精确比较数字序列。普通排序将输入保留在进程内存中，流式合并从每个输入读取一行，并在输出 inode 与某个输入匹配时缓冲结果。[入口点](src/bin/sort.rs) · [键比较](src/sort.rs) · [客户机检查](../tests/sort.py) · [POSIX sort](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/sort.html)

`uniq -c input` 输出每组相邻匹配的第一行以及该组中的行数。`-d` 仅保留重复组，`-u` 保留单行。`-f` 按 `LC_CTYPE` 的空白字符类跳过字段，然后 `-s` 按同一区域设置跳过字符。剩余文本逐字节相同的行才匹配。如果没有给出文件名，则使用 stdin 和 stdout。第二个操作数指定输出文件。命令在更改其长度之前检查它不指向同一 inode。[入口点](src/bin/uniq.rs) · [块行读取](src/bin/common/lines.rs) · [客户机检查](../tests/uniq.py) · [uniq 规范](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/uniq.html)

`sync` 请求写入待处理的文件系统更改，并在成功时返回状态 0。该命令作用于所有客户机文件系统。`make -C os exfat-check` 在带有打开描述符的情况下强制停止模拟器并用同一磁盘重新启动后，检查读取已写入的文件。[客户机命令](src/bin/sync.rs) · [POSIX 服务中的请求处理](../user/src/server/file_mapping.rs)

`tee [-ai] [file ...]` 将 stdin 复制到 stdout 和每个指定的文件。例如，`cat /etc/passwd | tee /tmp/accounts | wc -l` 保存副本并统计行数。`-a` 启用追加模式，`-i` 忽略 SIGINT。操作数 `-` 打开名为 `-` 的文件。该实用程序将每个读取的块发送给所有可用的接收者，并在打开或写入错误时返回非零状态。[源代码](src/bin/tee.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/tee.html)

`true` 和 `false` 分别以状态 0 和 1 退出。两个命令都忽略参数且不输出任何内容。shell 将它们作为内置命令执行，对于通过 `exec` 的直接调用，归档包含 `/bin/true` 和 `/bin/false`。

`echo [аргумент ...]` 用空格分隔参数并以换行结束该行。根据 XSI 规则，该命令将 `-n` 和 `--` 作为文本输出。序列 `\n` 和 `\0NNN` 指定字节，`\c` 立即终止输出。[源代码](src/bin/echo.rs)

`dirname [--] строка` 输出包含路径最后一个组件的目录。例如，`dirname /src/bin/sh` 输出 `/src/bin`。对于简单名称和空字符串，结果为 `.`，对于根，包括 `//`，返回 `/`。[源代码](src/bin/dirname.rs)

`basename [--] строка [суффикс]` 输出路径的最后一个组件，如果指定的后缀短于该组件则移除它。例如，`basename /src/main.rs .rs` 输出 `main`。对于空字符串，输出空字符串；对于仅由斜杠组成的路径，输出 `/`。[源代码](src/bin/basename.rs)

`head [-c число|-n число] [файл ...]` 复制每个文件的前几个字节或行。默认情况下，输出前十行。没有文件且使用操作数 `-` 时，命令读取 stdin。有多个文件时，每个输出以头部 `==> имя <==` 开始。在常规文件中，块读取后将位置恢复到输出数据之后。读取管道时，`head -n` 在所需换行处停止，因此 `(head -n 1; cat) < файл` 和 `cat файл | (head -n 1; cat)` 为 `cat` 保留剩余部分。[源代码](src/bin/head.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/head.html)

`tail [-f] [-c число|-n число] [файл]` 输出最后几个字节或行。默认情况下，输出最后十行。`+` 符号从开头指定位置开始输出，从一计数。没有文件且使用操作数 `-` 时，命令读取 stdin。`-f` 标志在常规文件或命名 FIFO 的打开描述符上等待新数据。对于 stdin 上的管道或 FIFO，此标志被忽略。[代码](src/bin/tail.rs) · [客户机检查](../tests/tail.py)

`printf format [argument ...]` 输出字符串、字节和 64 位整数。以引号开头的数值参数按 `LC_CTYPE` 转换为字符编码值（例如 UTF-8 中的 `é` 为 `233`）。例如，`printf '%2$s %1$04d\n' 7 ready` 输出 `ready 0007`。该格式对剩余参数重复。`%b` 解析参数中的转义序列，其中的 `\c` 终止输出。尚不支持浮点数格式和通过 `*` 指定宽度。[格式化代码](src/printf.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/printf.html)

`chmod [-R] mode file...` 更改文件权限。掩码可以用八进制数字指定，例如 `0640`，也可以用动作指定，例如 `u=rw,g=u,o-rwx`。在不含 `u`、`g`、`o` 或 `a` 的动作中，会考虑 `umask`。可以传入带前导减号的模式，如 `chmod -x file`，或采用可移植形式 `chmod -- -x file`。使用 `-R` 时，目录权限在其内容的权限之后更改。该工具会跟随作为操作数指定的符号链接，并跳过树内的符号链接。递归遍历最多持有两个目录描述符，并可处理长度超过 `PATH_MAX` 的嵌套路径。[入口点](src/bin/chmod.rs) · [权限解析](src/file_mode.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/chmod.html) · [客户机检查](../tests/chmod.py)

`chown owner[:group] file...` 在一次操作中更改所有者，并在必要时更改组。`chgrp group file...` 仅更改组。来自账户数据库的名称优先于数字解释。`-h` 更改符号链接本身。使用 `-R` 时，默认应用 `-P`，而 `-H` 会解引用操作数中的符号链接，`-L` 会在整棵树中解引用它们。遍历通过描述符应用更改，包括长度超过 `PATH_MAX` 的路径。[代码](src/ownership.rs) · [客户机检查](../tests/ownership.py)

`mkdir [-p] [-m mode] dir...` 创建目录。`-m` 用八进制或符号模式设置最终目录的权限。`-p` 接受已存在的目录，并在考虑 `umask` 的情况下创建缺失的父目录，且为所有者设置写和搜索权限。[mkdir 代码](src/bin/mkdir.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/mkdir.html)

`rmdir [-p] dir...` 删除空目录。使用 `-p` 时，该工具会向上追溯到父目录，直到耗尽路径组件或遇到错误。例如，`mkdir -p /tmp/work/cache`，然后 `cd /tmp` 和 `rmdir -p work/cache` 会在两个已创建的目录为空时删除它们。`dirname` 和 `rmdir -p` 中的父目录提取使用一个公共函数，该函数保留内部分隔符和 `..` 组件，以供文件系统后续解析。[路径解析](src/path.rs) · [rmdir 代码](src/bin/rmdir.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/rmdir.html)

`ln [-fs] [-L|-P] source... target` 创建硬链接，使用 `-s` 时会将源路径写入符号链接。如果目标指向目录，该工具会取每个源的最后一个名称作为新的目录项。对于硬链接，默认应用 `-P`，它引用符号链接本身。`-L` 会跟随它。使用 `-f` 进行替换需要临时目录空间和一个新链接。链接成功创建后才会替换目标。[ln 代码](src/bin/ln.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/ln.html)

`rm [-dfiRrv] file...` 删除目录项。`-d` 允许删除空目录，`-r` 和 `-R` 删除一棵树，`-v` 输出被删除的路径。`-i` 使用 `LC_MESSAGES` 中的 `yesexpr` 来确认。`-f` 禁用提示并忽略缺失的文件。递归遍历将符号链接作为单独项删除，并最多持有两个目录文件描述符。后代一次打开一个组件，因此其完整路径可以长于 `PATH_MAX`。`/`、`.` 和 `..` 受到保护，不会被删除。[rm 代码](src/bin/rm.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/rm.html)

`cp [-Pfip] source... target` 复制常规文件、FIFO 和可读设备的内容。对于现有 FIFO 或可写设备（例如 `/dev/null`），该命令按顺序传输所有字节，包括稀疏区域中的零。`cp -R [-H|-L|-P] [-fip] source... target` 还会复制目录，并为遇到的 FIFO 创建新节点。`-P` 复制符号链接本身，`-H` 跟随操作数中的符号链接，`-L` 跟随整个树中的符号链接。默认情况下，`-R` 使用 `-P`。`-p` 保留权限和时间戳，并尝试保留所有者和组。`-i` 使用 `LC_MESSAGES` 中的 `yesexpr` 请求确认，`-f` 允许在打开文件进行写入被拒绝时替换文件。在常规文件之间复制时，`cp` 传输通过 `SEEK_DATA` 和 `SEEK_HOLE` 获知的数据范围。在 exFAT 上，这会保留零尾部，而不通过 9P 传输其内容。同一路径用于跨卷 `mv`。遍历会存储目录读取位置，并使打开描述符的数量与深度无关。它相对于父目录打开每个组件，因此后代的完整路径可能超过 `PATH_MAX`。在 `/tmp` 中以及可写 exFAT 上，UNIX 套接字的副本会获得自己的文件系统节点，而没有绑定的端点。在 `/tmp` 中以及可写 exFAT 上，特权调用 `cp -R` 保留字符设备和块设备的类型及 `st_rdev`。在 `/tmp` 中以及 exFAT 上，`/dev/null` 和 `/dev/urandom` 的副本使用同一驱动程序，并获得自己的权限和 inode。当通过 `cp -P` 用符号链接替换目标，或通过 `cp -Rf` 用树内的特殊文件替换目标时，新节点会在通过 `renameat` 发布之前创建。如果由于空间不足而无法创建新节点，则先前的目标名称仍可访问。[cp 代码](src/bin/cp.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/cp.html)

`mv [-if] source... target` 重命名文件，或将一个或多个对象移动到已存在的目录中。例如，`mv /tmp/draft /tmp/final` 在单个文件系统内原子地重命名。`-i` 使用 `LC_MESSAGES` 中的 `yesexpr` 请求确认替换，`-f` 禁用提示；这些选项中最后一个生效。在卷之间移动时，该命令会在目标目录中以临时名称复制树，尝试保留元数据，并在发布副本后删除源。跨卷移动支持常规文件、目录、符号链接和 FIFO，前提是卷上可以创建此类节点。[mv 代码](src/bin/mv.rs) · [复制](src/file_copy.rs) · [删除](src/file_remove.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/mv.html)

`mkfifo [-m mode] file...` 在 `/tmp` 中创建命名管道。例如，`mkfifo -m 0640 /tmp/events` 创建模式为 `0640` 的管道，`test -p /tmp/events` 检查其类型。没有 `-m` 时，模式为 `0666`，并考虑 `umask`。要交换数据，请运行 `cat /tmp/events &`，然后运行 `printf 'ready\\n' >/tmp/events`。[mkfifo 代码](src/bin/mkfifo.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/mkfifo.html)

`touch [-acm] [-r ref_file|-t time|-d date_time] file...` 更改文件时间戳，并在考虑 `umask` 的情况下创建缺失的文件。`-c` 跳过缺失的文件。`-a` 和 `-m` 选择时间戳，`-r` 从指定文件复制它们，`-t` 接受紧凑日期，`-d` 接受带小数秒的 POSIX 日期。

不带 `Z` 后缀的时间根据 `TZ` 解释。默认使用 UTC。支持带偏移量和夏令时规则的 POSIX 字符串。如果不存在夏令时规则，则使用 `M3.2.0` 和 `M11.1.0` 转换。对于有歧义的本地时间，选择较早的时刻，而在时钟更改期间跳过的区间会产生错误。在地理名称中，`Etc/UTC` 可用。[工具](src/bin/touch.rs) · [日历计算](src/calendar.rs) · [文件时间戳](../user/README.zh-Hans.md#временные-метки-файлов)

`date [-u] [+format]` 输出客户机的日历时间。格式 `strftime` 使用 POSIX 语言环境，包括 ISO 周数和当前时区数据。`-u` 选择 UTC。操作数 `mmddhhmm[[cc]yy]` 通过 `clock_settime` 设置客户机时钟，这要求有效 UID 为 0。两个命令都使用公共日历和 `TZ` 规则。[工具](src/bin/date.rs) · [格式化](src/calendar_format.rs) · [客户机时钟](../user/README.zh-Hans.md#часы-posix-и-ожидание)

`link source target` 创建名为 `target` 的硬链接。两个名称引用同一文件。如果目标已存在，该命令会以错误退出。[入口点](src/bin/link.rs)

`unlink file` 在可写卷上删除单个文件名。出错时该命令以非零状态退出。[入口点](src/bin/unlink.rs) · [打开描述符的行为](../user/README.zh-Hans.md#запись-в-tmp)

<a id="измерение-времени-команды"></a>

<a id="command-timing"></a>

### 命令计时

内置命令 `times` 打印两行。第一行显示 shell 累积的用户和系统 CPU 时间，第二行显示其在等待期间获取了状态的已终止子进程的相应时间。

`time [-p] utility [argument...]` 使用当前环境运行命令，并通过 `PATH` 搜索不带斜杠的名称。例如，`time -p cat /sample` 将文件输出到 stdout，并在第 `real`、`user` 和 `sys` 行将经过时间、用户时间和系统时间打印到 stderr。默认使用相同的 C 语言环境格式。时间包括该命令及其终止被收集的后代。

`time` 传递命令的退出码。对于被信号终止的情况，使用代码 `128 + номер сигнала`。在等待期间，`time` 会在自身中阻塞 SIGINT 和 SIGQUIT，以便在命令被中断后打印统计信息。搜索失败产生 127，无法运行找到的命令产生 126。[入口点](src/bin/time.rs) · [CPU 记账](../user/README.zh-Hans.md#процессорное-время) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/time.html)

`timeout -k .2s 5s программа` 通过客户机命名空间运行程序，并按单调时钟等待它。时间到期时发送 SIGTERM，并在指定的 `-k` 间隔后向仍存活的进程发送 SIGKILL。默认情况下，由组中的进程接收信号；使用 `-f` 时，仅由启动的程序接收。`-s` 选择信号。第一个间隔为零时，计时器被禁用；发送给监视器的信号仍会被转发。时间到期时，代码为 124，而 `-p` 保留程序的等待结果，包括被信号终止的情况。[入口点](src/bin/timeout.rs) · [客户机检查](../tests/timeout.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/timeout.html)

`nohup программа [аргументы...]` 在忽略 `SIGHUP` 的情况下运行程序。如果 stdout 连接到终端，输出会追加到当前目录中的 `nohup.out` 或 `$HOME/nohup.out`。新文件获得权限 `0600`。终端 stderr 使用同一输出描述符，且预先重定向的流会被保留。[代码](src/bin/nohup.rs) · [客户机检查](../tests/nohup.py) · [POSIX.1-2024 nohup](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/nohup.html)

`logger -i -p local3.info -t deploy 'deploy complete'` 向客户机系统日志发送一条记录。默认使用 `user.notice`。没有字符串参数时，该工具从 stdin 或文件 `-f` 读取非空行。日志通过 POSIX 服务将记录输出到系统控制台，并在 9P 配置中使用控制台导出。一条记录限制为 1024 字节，包括头部和换行符。可打印 ASCII 之外的字节编码为 `\xNN`。[代码](src/bin/logger.rs) · [Rust 接口](../user/src/logging.rs) · [客户机检查](../tests/logger.py) · [POSIX.1-2024 logger](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/logger.html)

`sleep seconds` 根据微内核的单调计时器将进程挂起非负的秒数。可以指定小数，例如 `sleep 0.125`。持续时间向上舍入到计时器分辨率。收到 `SIGALRM` 时，该命令以代码 0 提前终止。[代码](src/bin/sleep.rs) · [客户机检查](../tests/sleep.py)

`kill [-s signal|-signal] pid...` 向进程和进程组发送信号，默认发送 `TERM`。信号 `0` 检查接收者是否存在以及是否有权向其发送信号。负的组 PID 可以在 `--` 之后传入。`kill -l [status]` 列出信号名称，或将信号编号或 shell 退出状态转换为名称。内置命令 `sh` 还接受 `%номер` 和其他 shell 作业指定。[代码](src/kill_command.rs) · [客户机检查](../tests/kill.py)

`env [-i] [name=value...] [utility [argument...]]` 使用指定的变量运行程序。`-i` 以空环境开始。重复赋值时，最后一个值生效，所得的 `PATH` 决定在哪里查找程序。没有程序名时，`env` 按名称的字节顺序每行一对地打印环境。[代码](src/bin/env.rs) · [客户机检查](../tests/env.py)

`xargs` 将 stdin 转换为一个或多个命令的参数。对于文件名，使用 `find путь -print0 | xargs -0 команда`。`-n` 限制每次调用的参数数量，`-L` 将每个逻辑行作为一个参数传递，`-I` 用字符串替换指定模板。`-s` 限制参数字符串的大小，`-x` 禁止在超过限制时缩小批次，`-E` 设置输入结束标记，`-r` 跳过空输入，`-t` 打印命令，`-p` 从控制终端读取确认，并用 `LC_MESSAGES` 中的 `yesexpr` 检查。文本模式按 `LC_CTYPE` 识别空白字符。[代码](src/bin/xargs.rs) · [客户机检查](../tests/xargs.py)

`nice [-n increment] utility [argument...]` 更改所运行命令的 nice 值。例如，`nice -n 5 wc -l /sample` 将 5 加到当前 nice 值上。默认添加 10。如果没有足够权限降低该值，程序会以原始优先级运行。`nice` 传递参数和环境，通过 `PATH` 查找命令，并返回其退出码。代码 126 和 127 分别表示找到的命令启动错误和命令不存在。[入口点](src/bin/nice.rs) · [进程优先级](../user/README.zh-Hans.md#приоритет-процессов) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/nice.html)

`renice [-g|-p|-u] -n increment ID...` 将指定量加到每个所选进程的 nice 值上。例如，`renice -n 3 -g 12` 更改组 12 中的所有进程。默认选择 PID。使用 `-u` 时，在 `/etc/passwd` 中查找名称，并按保存的 UID 选择进程。如果所选组中至少有一个进程对调用者不可访问，则该组的整个操作会以错误失败。[入口点](src/bin/renice.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/renice.html)

`id` 显示当前进程及其补充组的 UID 和 GID。如果有效标识符与真实标识符不同，则单独打印。`id -u` 和 `id -g` 打印单个有效标识符，`-r` 选择真实标识符，`-G` 打印所有不同的组。使用 `-n` 时，在可用的情况下打印名称。`id login` 的名称和数据从客户机 `/etc/passwd` 和 `/etc/group` 读取，并进行通常的读权限检查。[入口点](src/bin/id.rs) · [读取账户记录](../user/src/accounts.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/id.html)

`ps` 默认显示具有相同有效 UID 和控制终端的进程。`ps -A -o pid,ppid,pgid,state,nice,comm` 打印所有可用进程和所选字段。支持选择器 `-a`、`-A`、`-d`、`-e`、`-g`（按 SID）、`-G`（按真实 GID）、`-p`、`-t`、`-U` 和 `-u`。名称从客户机 `/etc/passwd` 和 `/etc/group` 读取。如果至少有一个选择器匹配，则该进程会包含在输出中。在 `-o comm=Команда` 中可以指定标题。对于不带标题的输出，例如使用 `ps -p "$$" -o pid= -o comm=`。

`-o` 当前的字段覆盖范围包括 `pid`、`ppid`、`pgid`、`sid`、`uid`、`euid`、`ruser`、`user`、`gid`、`egid`、`rgroup`、`group`、`nice`、`state`、`tty`、`etime`、`time`、`pcpu`、`vsz`、`comm` 和 `args`。`gid` 和 `egid` 打印数字。`rgroup` 和 `group` 打印真实组和有效组的名称，或在名称不可用时打印相应的 GID。`pcpu` 在进程生命周期内计算。`ps -A -o pid,vsz,comm` 显示映射内存的大小，单位为 KiB。`args` 显示该用户可用的原始参数列表的前缀。

`ps -f` 打印完整的 XSI 表。`UID` 显示所有者名称或数字 UID，`C` — 进程生命周期内的整数 CPU 百分比，`STIME` — 精确到秒的进程创建日期和时间，以及来自 `TZ` 的数字时区（默认为 UTC）。`CMD` 显示原始参数，如果参数不存在则显示方括号中的名称，或者对于已终止但尚未收集状态的进程显示 `<defunct>`。显式字段 `-o` 设置列的顺序和组成。

`ps -l` 打印带有数字有效 UID 的长 XSI 表。`F` 在 `exec` 之后对八进制标志 `1` 求和，在父进程更改后终止时对 `2` 求和，在被作业控制停止时对 `4` 求和。`PRI` 等于 `NI + 20`。较小的值对应较大的 CPU 时间片。`SZ` 以 4 KiB 的页为单位测量。`ADDR` 包含一个短横线，因为进程在虚拟内存模型中没有单一地址。`WCHAN` 显示等待类别，对于可运行和已终止的进程保持为空。`ps -lf` 合并两个表，并仅显示一次公共列。[入口点](src/bin/ps.rs) · [内核快照](../user/README.zh-Hans.md#состояние-процессов) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/ps.html)

`ps -l -n /etc/ps-names` 从最多 1024 字节的客户机文本文件中获取标签 `WCHAN`。行 `child waitchild` 将标准标签 `child` 替换为 `waitchild`。有效类别为 `ipc`、`deferred`、`uart`、`child`、`timer`、`signal`、`stop` 和 `word`，用于等待内存中的某个字。标签由拉丁字母、数字、点、下划线和连字符组成。空行和带有 `#` 的注释会被跳过。内置名称适用于其他类别。对于重复的类别、无效行或读取错误，`ps` 会打印诊断信息并返回代码 1。[名称列表解析器](src/bin/ps/namelist.rs)

`getconf OPEN_MAX` 显示进程的有效文件描述符限制，`getconf NAME_MAX /tmp` —— 卷上的名称限制，以及 `getconf PATH` —— 标准程序搜索路径。支持来自当前头文件 `<unistd.h>` 的名称和来自 `<limits.h>` 的数字常量。对于已知但尚不可用的值，该实用程序打印 `undefined` 并返回 0。查询错误产生代码 1 并在 stderr 上输出消息。`-v DCPU32_ILP32_OFFBIG` 选择与默认配置文件相同的值。标准 POSIX 编译配置文件的名称仍不可用。[入口点](src/bin/getconf.rs) · [配置接口](../user/README.zh-Hans.md#ограничения-пути-и-дескриптора) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/getconf.html)

`pathchk /tmp/new/report.txt` 通过客户机 POSIX 服务检查路径的有效性。它使用 9P 空间中的名称限制和目录搜索权限。如果缺失组件的名称适合所属卷，则是可接受的。`pathchk -pP -- ./report.txt` 对照最低 POSIX 限制检查可移植性，并拒绝空路径和以连字符开头的组件。成功时，该实用程序不打印任何内容并返回 0。[入口点](src/bin/pathchk.rs) · [客户机检查](../tests/pathchk.py) · [POSIX pathchk](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/pathchk.html)

`uname` 不带参数时打印操作系统名称 `DCPU-32`。参数 `-s`、`-n`、`-r`、`-v` 和 `-m` 分别选择操作系统名称、节点名称、发行版、版本和架构。`uname -a` 按此顺序打印所有字段。该实用程序安装在标准客户机磁盘的 `/bin` 中。[入口点](src/bin/uname.rs) · [Rust 和 C API](../user/README.zh-Hans.md#идентификация-системы) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/uname.html)

`expr 2 + 3 '*' 4` 打印 `14`，而 `expr root:0 : '\([a-z]*\)'` 使用 BRE 从字符串开头提取 `root`。算术使用有符号 64 位数字。字符串比较与 BRE 的排序元素和等价类遵循 `LC_COLLATE`，BRE 的字符类和匹配字符数遵循 `LC_CTYPE`。`getconf EXPR_NEST_MAX` 显示允许的括号深度（32）。返回代码 0 和 1 区分非零结果与零或空字符串。代码 2 表示表达式错误，代码 3 表示溢出或执行错误。[入口点](src/bin/expr.rs) · [求值](src/expr.rs) · [客户机检查](../tests/expr.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/expr.html)

`expand -t '4,8,16' file` 在指定位置将制表符替换为空格。默认步长为八列。`unexpand file` 压缩缩进，而 `-a` 和 `-t` 启用行内合适空格的转换。两个命令都可读取文件或标准输入，并按 `LC_CTYPE` 计算字符显示宽度。`unexpand` 也使用同一区域设置的空白字符类。[代码](src/tabs.rs) · [POSIX expand](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/expand.html) · [POSIX unexpand](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/unexpand.html)

`tabs` 在 stdout 终端上配置 VT510 和 xterm 的硬件制表位。不带参数的命令每八个位置设置制表符，而 `tabs -0` 清除它们。`tabs '1,10 +10 +10'` 设置绝对位置和增量。支持 XSI 模板以及通过 `-T` 或 `TERM` 选择终端。在发送控制序列之前，会考虑终端宽度对列表进行全面验证。[代码](src/bin/tabs.rs) · [客户机检查](../tests/tabs-command.py) · [POSIX tabs](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/tabs.html)

`fold -sw 40 file` 在最后一个符合 `LC_CTYPE` 的空白字符之后折行。默认宽度按区域设置的字符显示宽度计算，为 80 列。`-b` 按字节计数并保持字符完整。按列计数时，制表符前进到最近的八列位置，退格将位置左移，回车将其重置。没有 `-s` 时，该实用程序按块处理输入，并可能在行结束之前将完整的输出块沿管道向下传递。[入口点](src/bin/fold.rs) · [客户机检查](../tests/shell-root.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/fold.html)

`split -b 1k input /tmp/part-` 将文件拆分为 1024 字节的部分，从 `/tmp/part-aa` 开始。`-l` 设置行数，而 `-a` 更改字母后缀的长度。输入 `-` 表示 stdin。空输入产生零个文件。当后缀耗尽时，该实用程序保留已写入的部分并返回错误。[入口点](src/bin/split.rs) · [POSIX split](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/split.html)

`csplit -f part- input '/^chapter/' '{2}'` 在由 POSIX 基本正则表达式找到的行之前拆分文本。操作数 `%шаблон%` 跳过一个部分，整数设置行号，而 `{N}` 重复前一个操作数。`-n` 设置数字后缀的宽度，`-s` 禁用打印大小，`-k` 在出错时保留新部分。该实用程序通过 `-` 接受 stdin，并将输入和行索引存储在内存中。模式的字符解码和字符类遵循 `LC_CTYPE`，排序元素遵循 `LC_COLLATE`。[入口点](src/bin/csplit.rs) · [部分边界](src/bin/csplit/sections.rs) · [客户机检查](../tests/csplit.py) · [POSIX.1-2024 csplit](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/csplit.html)

`uuencode -m file file >file.uue` 使用名称和访问权限将二进制数据编码为 Base64。没有 `-m` 时，使用历史格式。`uudecode -o restored file.uue` 恢复字节和访问权限，而 `-o -` 和 `-o /dev/stdout` 将字节输出到 stdout。解码器在打开输出文件之前验证整个块，并将验证结果保存在内存中。[编码器](src/bin/uuencode.rs) · [解码器](src/bin/uudecode.rs) · [客户机检查](../tests/uuencode.py)

`sed -n -E 's/^([^:]+):.*$/\1/p' file` 运行流编辑器。脚本可以作为参数传递，由参数 `-e` 和 `-f` 组装，或与 stdin 一起使用。支持地址范围、带捕获的 BRE/ERE 替换、分支、保持缓冲区以及命令 `r` 和 `w`。输入文件形成单一的行流。正则表达式根据 `LC_CTYPE` 处理字符解码、字符类和大小写，并根据 `LC_COLLATE` 处理排序元素。全局替换在空匹配后前进一个完整字符。`y` 命令逐字符转换。地址、替换和字符转换可以使用多字节分隔符。`l` 命令保留当前编码的可打印字符，并按显示列折行。[入口点](src/bin/sed.rs) · [解析](src/bin/sed/script.rs) · [执行](src/bin/sed/execute.rs) · [客户机检查](../tests/sed.py) · [POSIX.1-2024 sed](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/sed.html)

`diff -u before after` 比较两个文件并带上下文打印更改。支持普通输出、上下文格式 `-c/-C` 和 `-u/-U`、编辑器命令输出 `-e/-f`、按 `LC_CTYPE` 比较空白字符的 `-b` 和目录遍历 `-r`。返回代码在匹配时为 0，在有差异时为 1，在出错时为 2。该实用程序将所比较的一对文件的内容保存在内存中。[入口点](src/bin/diff.rs) · [算法](src/bin/diff/changes.rs) · [格式](src/bin/diff/render.rs) · [客户机检查](../tests/diff.py) · [POSIX.1-2024 diff](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/diff.html)

`diff -u before after | patch target` 将更改应用于客户机文件。`patch` 读取普通格式和上下文格式 `diff`（包括统一格式），以及由 `diff -e` 创建的脚本。该实用程序按上下文搜索偏移块，将未应用的块保存到 `.rej`，并使用参数 `-b` 将原始文件保存到 `.orig`。结果通过同一目录中的临时文件发布。补丁和处理后文本的中间版本保存在内存中。[入口点](src/bin/patch.rs) · [格式](src/bin/patch/parse.rs) · [应用](src/bin/patch/apply.rs) · [客户机检查](../tests/patch.py) · [POSIX.1-2024 patch](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/patch.html)

`ed -s file < commands` 运行行编辑脚本。要从 `diff -e old new` 应用脚本，请将其传递给编辑器，并以命令 `w` 和 `q` 结束。编辑器支持范围、标记、使用 BRE 的搜索和替换、撤销，以及多行命令列表 `g` 和 `v`，并支持对 `G` 和 `V` 的交互式遍历。通过客户机 POSIX 写入会保留现有文件的身份，包括其硬链接。命令 `w` 就地覆盖文件。缓冲区和撤销快照保存在内存中。命令 `!`、`e !`、`r !` 和 `w !` 运行客户机 `/bin/sh`。命令的输出可以插入缓冲区，缓冲区行可以通过管道传递给命令。替换中的转义换行符会拆分缓冲区行。SIGINT 中断当前操作并使编辑器返回命令模式。SIGQUIT 被忽略。收到 SIGHUP 时，编辑器将修改后的非空缓冲区以权限 `0600` 保存到 `ed.hup`。如果当前目录不可写，它会尝试 `$HOME/ed.hup`。要继续工作，请打开生成的文件。搜索和替换遵循 `LC_CTYPE` 和 `LC_COLLATE`。全局命令和替换支持多字节分隔符。`l` 命令保留当前编码的可打印字符，对行内美元符号进行转义，并按显示列折行。[输入和输出](src/bin/ed.rs) · [缓冲区和命令](src/bin/ed/editor.rs) · [Shell 适配器](src/bin/ed/shell.rs) · [客户机检查](../tests/ed.py) · [POSIX.1-2024 ed](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/ed.html)

`pr -2 -h report file` 使用页眉和两列对文本分页。`-a` 从左到右填充列，`-m` 按行合并文件，`-n` 为行编号，而 `-t` 移除页眉和页边距。该实用程序在内存中保留一页。页眉日期取自文件修改时间；对于 stdin 和合并，使用客户机的当前时间。页眉日期按 `LC_TIME` 和 `TZ` 格式化。文本宽度、制表位和单字符选项参数遵循 `LC_CTYPE`。`-p` 在每页之前通过 `/dev/tty` 等待 Enter。[入口点](src/bin/pr.rs) · [页面布局](src/bin/pr/layout.rs) · [客户机检查](../tests/pr.py) · [POSIX.1-2024 pr](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/pr.html)

`cal 9 1752` 显示九月，并带有从 2 到 14 九月的过渡。`cal 1752` 输出全部十二个月，而 `cal` 不带操作数时根据客户机时钟和 `TZ` 选择当前月份。范围为从 1 到 9999 的年份。月份和星期名称来自 `LC_TIME`，并按显示列宽对齐。[入口点](src/bin/cal.rs) · [日历布局](src/bin/cal/layout.rs) · [客户机检查](../tests/cal.py) · [POSIX.1-2024 cal](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/cal.html)

`nl -b 'p^root:' /etc/passwd` 为匹配 BRE 的行编号。对于逻辑页的页眉、正文和页脚，规则分别设置。编号在一个页面的各节之间继续，并在移动到下一页时重置。`-p` 保留连续编号。没有编号的行没有前缀。`-d` 的分隔符和 `-l` 分组的空白行遵循 `LC_CTYPE`。BRE 的字符类和排序元素分别遵循 `LC_CTYPE` 和 `LC_COLLATE`。[入口点](src/bin/nl.rs) · [POSIX nl](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/nl.html)

`od -A x -t x1 -j 4 -N 16 file` 从第四个偏移量开始输出最多 16 字节。该实用程序将输入文件合并为单一流，并支持 DCPU‑32 ABI 的数字、字符和浮点格式。连续的相同组折叠为 `*`；使用 `-v` 时输出所有组。`-c` 和 `-t c` 按 `LC_CTYPE` 解码，并用 `**` 标记可打印字符的后续字节。浮点格式使用 `LC_NUMERIC` 指定的小数点字符。[入口点](src/bin/od.rs) · [POSIX od](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/od.html)

`file /bin/sh /dev/tty file.txt` 确定对象类型，并根据常规文件的初始字节识别其内容。`-h` 显示符号链接的目标，`-i` 将检查限制为元数据，`-m rules` 添加 POSIX magic 格式规则，而 `-M rules` 仅使用指定的规则，除非显式传递 `-d`。这些规则按 DCPU‑32 字节序读取数字，并支持在任意偏移量处进行检查。[入口点](src/bin/file.rs) · [Magic 规则](src/bin/file/magic.rs) · [客户机检查](../tests/file.py) · [POSIX.1-2024 file](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/file.html)

`ar -rc libapp.a util.o` 创建带有 ELF32 小端符号索引的 GNU/SysV 库。`ar -t libapp.a` 输出文件列表，`ar -p libapp.a util.o` 打印字节，而 `ar -xC libapp.a` 提取文件而不覆盖。保留长名称。更改通过临时文件原子发布。当前实现将源归档和新版本保存在客户机进程的内存中。[入口点](src/bin/ar.rs) · [归档格式](src/bin/common/ar_encode.rs) · [客户机检查](../tests/ar-command.py) · [POSIX.1-2024 ar](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/ar.html)

`nm -APg libapp.a` 输出外部符号及其归档和对象名称。该命令读取 ELF32 小端和常规 `ar` 归档，包括具有长名称的归档。`-u` 选择未定义符号，`-v` 按值排序，而 `-t d|o|x` 设置数字基数。没有符号表的可执行 ELF 会产生一条消息和成功的退出代码。[入口点](src/bin/nm.rs) · [读取 ELF](src/bin/common/elf32.rs) · [客户机检查](../tests/nm-command.py) · [POSIX.1-2024 nm](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/nm.html)

`strip app.elf libapp.a` 从 ELF32 小端可执行文件中移除调试节和静态符号。加载段保留其偏移量。目标文件保留链接所需的符号和重定位。对于修改过的归档，会重建 GNU/SysV 索引。[入口点](src/bin/strip.rs) · [ELF 转换](src/bin/strip/elf.rs) · [客户机检查](../tests/strip-command.py) · [POSIX.1-2024 strip](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/strip.html)

`asa listing.txt` 转换 FORTRAN 报告每行的第一个字节。空格开启常规行，`0` 添加换行，`1` 输出换页字符，而 `+` 将前一个换行替换为回车。输入文件之间的边界不会中断控制字符处理。[入口点](src/bin/asa.rs) · [POSIX.1-2024 asa](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/asa.html)

`what -s app.elf` 在 SCCS 标记 `@(#)` 之后搜索标识符。没有 `-s` 时，该命令输出每个文件中的所有标识符。使用 `-s` 时，它在找到第一个匹配行后立即移动到下一个文件，包括从 FIFO 读取时。[入口点](src/bin/what.rs) · [客户机检查 asa 和 what](../tests/asa-what.py) · [POSIX.1-2024 what](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/what.html)

`compress file` 创建 LZW 归档 `.Z`，而 `compress -g file` 创建 GZIP `.gz`。`-m lzw|gzip|deflate` 选择格式，而 `-b` 设置 LZW 代码宽度或 DEFLATE 级别。`uncompress` 恢复文件，而 `zcat` 将两种格式解压缩到 stdout。这些命令按块读写。就地处理时，仅在完成的文件发布后才删除源文件。对于具有多个硬链接的文件，请通过 `-c` 输出到 stdout。[入口点](src/bin/compress.rs) · [通用适配器](src/bin/common/compress/mod.rs) · [客户机检查](../tests/compress-command.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/compress.html)

`ipcrm -q ID -S KEY -M KEY` 移除 System V 消息队列、信号量集和共享内存段。小写选项 `-q`、`-s`、`-m` 接受 ID，而大写选项 `-Q`、`-S`、`-M` 接受键。权限由 POSIX 服务根据调用进程的凭据进行检查。已附加的共享内存在最后一次分离之前仍可访问。[入口点](src/bin/ipcrm.rs) · [客户机检查](../tests/ipcrm-command.py) · [POSIX.1-2024 ipcrm](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/ipcrm.html)

`pax -w -f backup.tar project` 创建 USTAR 流式归档。`pax -f backup.tar` 显示内容，`pax -r -f backup.tar` 将其解压到当前目录，`pax -rw project destination` 复制目录树。要通过管道交换，请使用 `pax -w project | (cd destination && pax -r)`。解压时，路径通过客户机 POSIX 和 9P 相对于目录文件描述符打开。绝对名称、`..` 组件以及父组件中的符号链接会被拒绝。默认情况下，写入使用 USTAR。`-x pax` 选项在扩展头中保留长路径、链接目标、含任意字节的名称以及纳秒时间戳。添加条目时，`-a` 确定非空归档的格式，并拒绝不匹配的 `-x`。向带有全局 pax 头的归档追加时，其字段会转移到现有条目的头中，以便新条目保留自己的元数据。`pax -w -x cpio -f backup.cpio project` 写入可移植 ASCII CPIO（`odc`，签名 `070707`）。从管道读取时也能识别此格式。硬链接会为常规文件、符号链接、FIFO 和设备节点保留。从 CPIO 选择性解压时，内容可在任意选定的名称下获得。[入口点](src/bin/pax.rs) · [解压](src/bin/pax/extract.rs) · [CPIO 编解码器](src/bin/pax/cpio.rs) · [客户机检查](../tests/pax-command.py)

`pax -wu -f backup.tar project` 添加新路径，并追加修改时间戳更晚的文件版本。现有归档决定格式。与 `-a` 一样，该实用程序在成功完成写入后发布更新后的归档。

在解压模式下，`-u` 将每个条目的时间与目标文件进行比较。如果目标位置目录自身的时间戳更新，其子项仍会单独检查。与 `-n` 结合使用时，因时间而跳过的匹配仍保留选择下一个合适条目的可能性。不匹配错误意味着该名称在归档中根本不存在。

`pax -r -f backup.tar -s '#^project#restored#' project` 按条目的原始名称选择条目，并用新名称解压它们。`-s` 规则使用 POSIX BRE，并应用到第一个匹配为止。`g` 和 `p` 标志分别替换所有匹配并打印替换结果。`S` 标志启用符号链接目标中的替换。硬链接目标与文件名一起转换。[路径替换](src/bin/pax/rename.rs)

`-X` 选项在写入和复制时包含卷边界处的目录，但不遍历其内容。边界由每个源操作数的 `st_dev` 确定。使用 `-L` 时，此规则也适用于通过符号链接打开的目录。[源遍历](src/bin/pax/create.rs)

`pax -rwl project destination` 在文件系统允许的情况下创建指向源文件的硬链接。如果文件无法链接，例如跨卷，该实用程序会复制内容。没有 `-H` 和 `-L` 时，命令链接符号链接本身。使用这些选项时，它链接其指向的对象。[通过文件描述符复制](src/bin/pax/extract.rs)

`cat backup.tar | pax -ri` 从管道读取归档，并在 `/dev/tty` 中提示输入名称。空字符串跳过该条目，`.` 接受建议的名称，EOF 中止操作。在写入和复制模式下，`-i` 的工作方式相同。`-s` 替换在提示之前应用。[交互式重命名](src/bin/pax/rename.rs)

在写入和解压 USTAR、PAX 和 CPIO 归档时，`pax` 传输字符和块节点的类型、权限、编号和硬链接。对于复制，`pax -rw`，适用相同规则。节点通过 `mknodat` 以调用进程的权限恢复。在 USTAR 和 PAX 中，编号存储在 `devmajor` 和 `devminor` 字段中。CPIO 将客户机 `st_rdev` 存储在六位八进制字段 `c_rdev` 中。如果编号不适合，归档条目会失败并报错。[客户机检查](../tests/pax-command.py) · [POSIX pax](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/pax.html)

在详细列表中，`pax -v -f backup.tar` 显示权限、链接数、所有者、组、大小或设备编号、日期和名称。日期使用 `ls -l` 格式和 `TZ` 时区。对于 CPIO，链接数取自头；对于没有此类字段的 USTAR 和 PAX，输出 1。重复的 CPIO inode 和 USTAR/PAX 硬链接条目在 `==` 之后显示目标。[详细列表](src/bin/pax/listopt.rs)

在解压、写入和复制时，`-v` 在处理数据之前将最终条目名称输出到 stderr。处理完成时出现换行。出错时，诊断信息从单独一行开始。

`pax -f backup.tar -o 'listopt=%(size)8u %F'` 输出每个选定条目的大小和路径。可以访问 USTAR、PAX 和 CPIO 头的字段。格式 `%T`、`%M`、`%D`、`%F` 和 `%L` 分别输出时间、模式、设备、路径和符号链接目标。详细列表和 `%T` 的日期时间使用 `LC_TIME` 和 `TZ`。多个 `-o listopt=…` 按参数顺序组合为单个格式。[列表格式化](src/bin/pax/listopt.rs)

`pax -f backup.cpio -o 'listopt=%(c_filedata).32s %F'` 输出每个选定 CPIO 条目数据的前 32 字节。该字段包括归档中符号链接目标的字节。单个 `%s` 将数据作为流写入。重复和其他转换可能会将一个条目的数据保留在内存中。

`pax -wt -x pax -f backup.tar project` 恢复读取的源文件、目录以及保存为链接的对象的访问时间。读取文件后写入归档失败不会取消恢复其时间戳的尝试。源的修改时间会被保留。

`pax -w -x pax -o times -f backup.tar project` 将 `atime` 和 `mtime` 写入 PAX 扩展头。这些字段默认也会保留。复制时，`pax -rw -x pax -o times project destination` 按照 `-p` 的规则传输两个时间戳。读取时，精度高于纳秒的时间戳会舍入到同一时刻或更早时刻的最近纳秒。

`pax -r -pp -f backup.tar` 无论 `umask` 如何，都保留目录的权限和粘滞位。要恢复 setuid 和 setgid，请指定 `-pe` 或 `-ppo`。这些位仅在两个所有者标识符都成功恢复后应用。[元数据恢复](src/bin/pax/extract.rs)

`pax -w -x pax -o linkdata -f backup.tar project` 在每个硬链接名称下写入内容。这会增加归档大小，但选定的名称可以单独解压。解压多个名称时，`pax` 恢复共享 inode。[写入归档数据](src/bin/pax/tar.rs)

`pax -f backup.tar -o 'delete=security.*,delete=atime,listopt=%F %(atime)s'` 忽略扩展头的选定字段。读取时，优先级返回基本头，条目边界由归档中的数据大小确定。写入时，`-x pax` 跳过匹配的字段。如果所需值在没有此类字段的情况下无法在 USTAR 中表示，条目会失败并报错。[头处理](src/bin/pax/tar.rs)

`pax -w -x pax -o 'exthdr.name=%d/meta.%p/%f' -f backup.tar project` 设置 PAX 服务条目的名称。替换 `%d`、`%f`、`%p` 和 `%%` 分别产生目录、文件名、PID 和百分号。模板使用重命名后的路径。如果服务条目名称不适合 USTAR 头，使用用户模板的条目会失败并报错。[PAX 编解码器](src/bin/pax/tar.rs)

`pax -w -x pax -o 'comment=release,mtime:=123.25' -f backup.tar project` 将注释写入全局头，并设置每个条目的时间。读取时，`key=value` 让位于本地归档字段，`key:=value` 优先。`globexthdr.name` 使用替换 `%p`、`%n` 和 `%%` 配置全局头名称。追加时，新的全局字段仅适用于新条目。在所有者保留模式下，名称 `uname` 和 `gname` 通过客户机用户和组数据库解析。[PAX 参数处理](src/bin/pax/tar.rs)

解压时，`pax -o invalid=bypass` 跳过名称无效的条目。如果文件系统可以接受，`invalid=binary` 保留名称字节。`invalid=rename` 请求在终端中替换，`invalid=write` 将无效的 UTF‑8 序列和 NUL 替换为字符 `�`。过长的名称需要交互式替换。`invalid=UTF-8` 允许在客户机未知转换的情况下保留原始编码。[名称检查](src/bin/pax/invalid.rs)

`ipcs -a` 输出 System V 消息队列、共享内存和信号量的状态。`-qms` 选择对象类型，`-bcopt` 添加列。POSIX 服务返回对象的一致快照。用户可以看到自己的对象、自己创建的对象以及自己拥有读权限的记录。该命令在客户机文件系统中查找所有者和组名称。[入口点](src/bin/ipcs.rs) · [IPC 快照](../user/src/ipc_status.rs) · [客户机检查](../tests/ipcs-command.py) · [POSIX.1-2024 ipcs](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/ipcs.html)

`strings -a -t x -n 6 /bin/sh` 输出至少六个字符的可打印序列，并带有十六进制字节偏移。默认情况下，最小值为四，且隐藏偏移。`-t d` 和 `-t o` 选择十进制和八进制表示法。该实用程序始终扫描整个文件，包括 ELF，并在没有操作数时读取 stdin。`LC_CTYPE` 决定字符的解码方式和可打印性。最小长度按字符计数，`-t` 输出字节偏移。不可打印字符、无效字节或文件结尾都会终止序列。[入口点](src/bin/strings.rs) · [流式扫描器](src/bin/strings/scan.rs) · [客户机检查](../tests/strings-command.py) · [POSIX.1-2024 strings](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/strings.html)

`dd if=/archive.bin of=/tmp/part bs=4k skip=2 count=1` 通过客户机文件服务在跳过前两个块后复制一个块。`ibs` 和 `obs` 独立设置大小，`iflags=fullblock` 组装来自管道的短读取。`seek` 保留输出文件的前缀，`conv=notrunc` 还保留尾部。`count=0` 执行打开和定位而不读取输入块。大小写转换、`swab`、固定记录 `block` 和 `unblock` 以及 ASCII/EBCDIC 表均可用。完成时和收到 SIGINT 时，块报告会发送到 stderr。[入口点](src/bin/dd.rs) · [记录转换](src/bin/dd/records.rs) · [客户机检查](../tests/dd.py) · [POSIX.1-2024 dd](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/dd.html)

`gencat /tmp/app.cat /app.msg` 将消息文本与现有目录合并。集合由 `$set` 指令定义，集合由 `$delset` 删除，不带空格和文本的消息编号删除单条消息。例如，`printf '1 hello\n' | gencat /tmp/app.cat -` 在默认集合中创建消息 1。操作数 `-` 代替目录选择 stdout。完成的目录可通过 `catopen()` 和 `catgets()` 供客户机 libc 使用。写入文件时，该实用程序在同一文件系统目录中准备新目录，并通过 `rename()` 替换名称。[入口点](src/bin/gencat.rs) · [源解析](src/bin/gencat/source.rs) · [客户机检查](../tests/gencat.py) · [POSIX.1-2024 gencat](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/gencat.html)

`xgettext -n -d app source.c` 从 C 中提取翻译键并创建 `app.po`。来自所有域的 `gettext()` 系列参数最终进入单个目录。`-K TR:1` 添加自己的标记，`-a -x exclude.po` 提取所有字符串字面量（指定例外除外），`-j` 将键追加到现有目录。该命令读取 C 而不经过预处理器。新目录包含两条复数形式的规则，翻译人员可以将其替换为目标区域设置的规则。填充后的 PO 由 `msgfmt` 命令编译。[入口点](src/bin/xgettext.rs) · [C 解析](src/bin/xgettext/source.rs) · [客户机检查](../tests/xgettext.py) · [POSIX.1-2024 xgettext](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/xgettext.html)

`msgfmt -cv -o app.mo app.po` 将 PO 目录编译为 GNU MO。支持多行字符串、复数形式、`domain` 节，以及通过 `-D` 查找条目。`-f` 选项启用 `fuzzy` 条目，`-cv` 检查 `c-format` 条目的边界行翻译和参数类型 `printf`。完成的文件通过同一目录中的临时文件发布。客户机 libc 通过 `gettext()` 和 `ngettext()` 读取此类目录。[区域设置和域设置](../user/README.zh-Hans.md#переводы-gettext) [入口点](src/bin/msgfmt.rs) · [PO 解析](src/bin/msgfmt/po.rs) · [MO 写入](src/bin/msgfmt/mo.rs) · [客户机检查](../tests/msgfmt.py) · [POSIX.1-2024 msgfmt](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/msgfmt.html)

`TEXTDOMAINDIR=/usr/share/locale LC_MESSAGES=fr gettext app 'hello'` 从域 `app` 读取翻译。域按以下顺序选择：操作数、`-d` 选项或 `TEXTDOMAIN`。`ngettext app 'one file' '%d files' 2` 按目录选择复数形式。默认情况下，两个命令都保留反斜杠并写入字符串而不添加换行。`-e` 处理 C 转义，`gettext -s` 用空格连接消息并添加换行，可通过 `-n` 禁用。[命令](src/bin/common/gettext_command.rs) · [客户机检查](../tests/libintl.py) · [POSIX.1-2024 gettext](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/gettext.html)

`tr '[:lower:]' '[:upper:]'` 使用当前单字节区域设置的大小写映射将字符转换为大写。该实用程序理解替换字符串中的范围、类、八进制代码和重复。`-d` 删除选定的字节，`-c` 按字节数值顺序选择补集，`-C` 使用 `LC_CTYPE` 的字符集并按 `LC_COLLATE` 排序，`-s` 在转换后压缩重复。对于较短的替换字符串，其最后一个字节会重复。在 UTF-8 区域设置中，普通替换、删除和压缩以完整字符为单位，并支持字符类和连续八进制转义表示的字符。[入口点](src/bin/tr.rs) · [POSIX tr](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/tr.html)

`join -t : -1 3 -2 3 -o 0,1.1,2.1 /etc/passwd /etc/group` 按第三个字段匹配已排序的记录，并输出键和名称。重复的键按输入顺序产生所有记录对。`-a` 包含指定文件中未匹配的行，`-v` 仅保留它们，`-e` 填充通过 `-o` 选择的空字段。键比较与 `sort` 共用 `LC_COLLATE` 排序规则。排序权重相同的键会匹配，即使字节不同。默认按 `LC_CTYPE` 中连续的空白字符分隔输入字段，输出字段之间使用一个空格。`-o` 列表接受逗号或区域设置中的空白字符。`-t` 使用 `LC_CTYPE` 中的单个字符分隔输入和输出，并保留相邻分隔符之间的空字段。 [入口点](src/bin/join.rs) · [POSIX join](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/join.html)

`tsort [-w] [file]` 从文件或标准输入读取名称对。例如，`printf 'headers objects\nobjects program\n' | tsort` 将在单独的行上输出 `headers`、`objects` 和 `program`。遇到循环时，该命令在 stderr 中列出其节点并继续输出。`-w` 选项返回检测到的循环数，最大为 124。状态 125 保留用于输入、输出和参数错误。[实用程序](src/bin/tsort.rs) · [算法](src/bin/tsort/graph.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/tsort.html)

`sort file1 | comm -12 - file2` 在 `file2` 使用相同的 `LC_COLLATE` 排序时输出公共行。排序权重相同的行按字节排列，只有完全相同的行才匹配。没有过滤器时，`comm` 为第一个文件的行、第二个文件的行以及匹配项输出三列。`-1`、`-2` 和 `-3` 选项隐藏相应的列。重复项按对匹配。[入口点](src/bin/comm.rs) · [客户机检查](../tests/shell-root.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/comm.html)

`paste -d ',' /etc/passwd /etc/group` 用逗号连接对应的行。`-s` 将每个文件的所有行连接为一行。每个 `-` 操作数从单个 stdin 读取，因此 `paste - -` 将输入拆分为成对的行。分隔符列表按 `LC_CTYPE` 的完整字符循环。`\0` 表示空分隔符。[入口点](src/bin/paste.rs) · [客户机检查](../tests/shell-root.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/paste.html)

`grep` 通过客户机文件服务读取文件，支持标准输入和管道。例如，`grep -n '^root:' /etc/passwd` 在归档根目录中搜索，而 `grep -Fix root` 以不区分大小写的方式匹配整行。默认采用基本正则表达式（BRE）。还支持用 `-E` 选择扩展正则表达式（ERE），用 `-F` 匹配整行，重复使用 `-e`，通过 `-f` 从文件读取模式，用 `-c`、`-l` 和 `-n` 控制输出，用 `-q` 启用静默模式，以及用 `-v` 反转匹配。BRE 搜索支持反向引用，例如 `grep -x '\(..\)\1'` 会选中由两个相同的双字符组合构成的行。不区分大小写的 BRE、ERE 和固定字符串搜索均采用所选的 `LC_CTYPE`。例如，`LC_ALL=C.UTF-8 grep -Fix k` 可以匹配包含 `K` 的行。在这种模式下，固定字符串搜索按完整字符比较，并输出原始字节。[入口点](src/bin/grep.rs) · [模式选择](src/bin/grep/patterns.rs) · [客户机测试](../tests/shell-root.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/grep.html)

`logname` 打印当前控制台会话的登录名。在通过 `make -C os shell` 启动的 shell 中，该命令将从 `/etc/console-login` 输出 `root`。重定向 stdin 和 `LOGNAME` 变量不会影响输出。[入口点](src/bin/logname.rs) · [读取会话记录](../user/src/login.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/logname.html)

`who` 列出客户机 utmpx 数据库中已注册的会话。在启动配置文件中，`shell-image` 第一个 shell 从 `/etc/console-login` 记录启动时间和用户登录。通过 `exec` 重新运行该 shell 会保留原始记录。`who am i` 和 `who -m` 选择当前会话控制终端的记录，即使 stdin 被重定向也是如此。`who -q` 输出会话的名称和数量，`who -T` 显示写入终端的权限。指定一个自定义 utmpx DCPU-32 格式的文件以读取保存的副本。`-b`、`-l`、`-p` 和 `-d` 选项显示已发布的事件。`who -t` 从微内核获取最后一次时间更改前后的时间戳。当显式指定文件时，命令从该文件读取时间事件。日期和时间按 `LC_TIME` 和 `TZ` 格式化。对于 `who -u`，空闲时间根据设备上最后一次输入的日历时间戳计算。系统时钟更改后，计算会反映新时钟下的差值。如果账户不包含退出状态，或设备尚未记录输入，命令会在相应字段输出 `?`。系统没有运行级别，因此 `-r` 不输出任何记录。[入口点](src/bin/who.rs) · [读取数据库](../user/src/utmpx/database.rs) · [客户机检查](../tests/who.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/who.html)

`tty` 显示在 stdin 上打开的设备的名称。在客户机控制台中，该命令打印 `/dev/tty` 并返回 0。`tty </dev/null` 命令打印 `not a tty` 并返回 1。在参数或 I/O 错误时，它返回 2 并向 stderr 输出诊断信息。该工具将输入字节留在描述符中供下一条命令使用。[入口点](src/bin/tty.rs) · [终端名称查询](../user/src/client.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/tty.html)

`stty -a` 显示 stdin 上客户机终端窗口大小、速度、标志和控制字符。不带参数时，命令输出窗口大小、速度以及与启动设置的差异。`stty size` 输出行数和列数，`stty rows 30 cols 100` 更改大小。`stty speed` 以波特为单位显示输出速度，`stty 115200` 更改两个速度，`stty ispeed 9600 ospeed 115200` 分别设置它们。支持来自 `termios.h` 的输入、输出和本地模式标志，操作数 `min`、`time`、`sane`、`ek`、`nl`、`-nl` 以及控制字符，例如 `stty intr '^C'` 或 `stty quit undef`。[入口点](src/bin/stty.rs) · [终端 API](../user/README.zh-Hans.md) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/stty.html)

在客户机 shell 中，`saved=$(stty -g)` 保存属性，`stty "$saved"` 恢复它们。通过 `stty size` 单独保存窗口大小。格式 `dcpu32-v5` 包含两个速度和 `echoctl`。读取格式 `dcpu32-v1`–`dcpu32-v4` 时，字符串中不存在的设置保留其当前值。该工具在解析完所有操作数后通过 `tcsetattr` 应用属性。端到端测试在两个文本启动配置文件中运行此场景。[POSIX 服务客户端](../user/src/client.rs) · [客户机测试](../tests/programs.py)

`mesg` 显示或更改其他用户写入终端的权限。该工具按顺序检查 stdin、stdout 和 stderr。`mesg y` 启用组写入和其他用户写入，`mesg n` 禁用它们。9P 服务器在从 PTY 或启动控制台的 `/dev/console` 上应用该模式。新的打开操作会检查当前模式。它可以由所有者或 root 更改。[入口点](src/bin/mesg.rs) · [客户机检查](../tests/who.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/mesg.html)

`write user [terminal]` 在 utmpx 中查找接收者的会话，并通过文件服务打开其终端进行写入。如果未指定终端，命令选择第一个可写入的终端。新打开的权限由设备模式决定，`mesg` 会更改该模式。文本可以从标准输入、文件或通过管道传递。发送者需要一个已注册的带终端会话。该命令按原编码发送 `LC_CTYPE` 定义的可打印字符和空白字符。接收方的终端应使用相同的编码。无法识别的字节和其他不可打印字节以八进制转义显示。[入口点](src/bin/write.rs) · [客户机检查](../tests/who.py) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/write.html)

<a id="десятичные-вычисления"></a>

<a id="decimal-calculations"></a>

## 十进制计算

运行 `make -C os shell` 并在客户机中执行 `printf 'scale=20; 1/7\n' | bc`。该工具按参数顺序处理文件，然后读取 stdin。支持多字整数的十进制计算、标量变量、`sqrt`、`length`、`scale` 以及寄存器 `ibase` 和 `obase`。寄存器 `scale` 的最大值为 4096 位小数。块、`if`、循环 `while` 和 `for`、`break` 命令以及 `++` 和 `--` 操作均可工作。

数组接受从 0 到 2047 的索引，并截断小数部分。未写入的元素为零。用户函数支持 `define`、`auto`、`return` 以及最多 32 层嵌套调用。参数和局部变量对被调用函数可见，并在返回时恢复。`f(a[])` 语法传递数组的副本。[函数解析和调用栈](src/bc/function.rs)

`bc -l` 设置初始 `scale=20` 并添加正弦 `s`、余弦 `c`、反正切 `a`、自然对数 `l`、指数 `e` 以及第一类贝塞尔函数 `j`。这些函数使用当前 `scale` 返回结果并保留其值。例如，`printf 'scale=32; 4*a(1)\n' | bc -l`。客户机实现将中间精度限制为 12288 位数字，并将贝塞尔函数的绝对阶数限制为 4096。[数学库](src/bc/number/math.rs)

入口点通过客户机描述符读取文件。解析器将类型化表达式传递给求值器，数值模块根据 `bc` 的规则实现缩放和截断。[命令](src/bin/bc.rs) · [数值模块](src/bc/number.rs) · [客户机检查](../tests/bc.py) · [POSIX `bc`](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/bc.html)

<a id="управление-терминалом"></a>

<a id="terminal-control"></a>

## 终端控制

`more -n 8 /etc/passwd` 一次输出七行，为提示符保留第八行。空格和 `b` 翻页，`j` 和 `k` 按行移动，`/выражение` 和 `?выражение` 使用基本正则表达式搜索，`:n` 和 `:p` 切换文件。`q` 结束查看。`more -s <input >output` 压缩连续空行。当 stdout 被重定向时，普通复制即使最后一行没有 LF 也会保留它。

文件通过客户机 POSIX 服务打开。`:e имя` 命令根据 shell 规则展开名称并从第一页打开文件。空参数会重新打开当前文件，`:e #` 返回上一个文件。打开错误会保留当前屏幕。`R` 重新读取已打开的常规文件，对于管道则从缓冲区重新输出当前屏幕。

`v` 命令从 `EDITOR` 启动编辑器，或按 `PATH` 搜索 `vi`。对于 `vi` 和 `ex`，它传递 `-c` 以及源文件第一个可见行的编号。编辑器退出后，查看从同一页继续。[启动编辑器](src/bin/more/editor.rs)

`=` 或 Ctrl+G 在列表中显示当前文件。对于常规文件，程序还输出源行号、从文件开头起的字节偏移、大小以及当前位臵之前字节的百分比。位臵指向下一个屏幕行的开头。对于 stdin 和短于一页的文件，只输出名称和列表中的位臵。

查看管道时，读取下一页在用户命令时开始。宽度可通过 `COLUMNS` 固定，高度可通过 `LINES` 或 `-n` 固定。使用 `SIGWINCH` 时，该工具更新从终端接收的尺寸，重新计算换行，并保留文件中的当前位臵。`SIGCONT` 即使尺寸相同也会重绘页面。重绘管道时，该工具使用已读取的行。

`more -t имя` 从工作目录中文件 `tags` 的标签开始查看。在该实用程序内部，`:t имя` 跳转到标签。支持行号和带锚点 `^` 和 `$` 的字面模式 `/…/` 和 `?…?`。一起使用时，`-t` 确定起始位置，然后执行 `-p`。[读取标签](src/bin/more/tags.rs) · [POSIX `ctags` 格式](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/ctags.html)

`ctags example.c example.h` 创建一个排序文件 `tags`。它包括函数定义、`typedef` 名称和带参数的宏。`-f путь` 选择另一个文件，`-a` 将记录与现有记录合并，`-x` 将带行号和行文本的列表输出到 stdout。在 `ctags example.c` 之后，`more -t Mexample` 命令打开 `main` 的定义。解析支持具有单独参数声明的定义，并在分词前连接以反斜杠续行的行。标签保留源行的地址。在这种情况下，宏和条件指令不会被求值。[命令](src/bin/ctags.rs) · [C 解析](src/bin/ctags/c.rs) · [客户机检查](../tests/ctags.py)

单个 `-p` 参数接受一个初始命令。当前版本将读取的行存储在内存中，以便向后移动和搜索。[入口点](src/bin/more.rs) · [终端尺寸和信号](src/bin/more/resize.rs) · [屏幕行和导航](src/bin/more/page.rs) · [客户机检查](../tests/more.py) · [POSIX `more`](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/more.html)

运行 `make -C os shell` 并在客户机中执行 `tput -T vt510 clear`。`-T` 参数优先于 `TERM`。当 `TERM` 为空或不存在时，该工具选择 VT510。与 Curses 共享的加载器按 `TERMINFO`、在 `$HOME/.terminfo` 中、按 `TERMINFO_DIRS` 查找编译的配置文件，然后在系统目录中查找。如果文件不存在，则内置配置文件 `vt510`、`xterm`、`xterm-256color` 和 `dumb` 可用。

`clear` 命令输出清屏字符串。`init` 命令使用字符串 `is1`–`is3`，`reset` 优先使用相应的字符串 `rs1`–`rs3`。缺失的字符串会被跳过。输出通过 stdout 进行，并考虑配置文件中的延迟。`make -C os shell-check` 检查内置配置文件，并通过直接文件服务和 9P 从归档加载记录。[入口点](src/bin/tput.rs) · [terminfo 加载器](../user/src/curses/terminfo/ffi.rs) · [客户机检查](../tests/tput.py) · [POSIX `tput`](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/tput.html)

<a id="поиск-процессов-по-файлу"></a>

<a id="finding-processes-by-file"></a>

## 按文件查找进程

在有效 UID 为 0 的客户机 shell 中，运行 `fuser -u /dev/tty` 以查看使用终端的进程的 PID 和所有者名称。`fuser -c /tmp` 在整个卷中搜索进程，`fuser -f /tmp/file` 将搜索限制在指定文件。标识符输出到 stdout。文件名、使用原因和用户名输出到 stderr。字母 `o`、`c` 和 `r` 分别表示打开的描符、工作目录和进程根。

POSIX 服务在调用者的命名空间中解析路径，并按设备和 inode 匹配文件。快照涵盖在 POSIX 服务中注册的进程。启动磁盘由服务的内部块端口表示，因此要搜索已挂载的卷，请指定其目录。[工具](src/bin/fuser.rs) · [POSIX 服务中的快照](../user/src/server/file_usage.rs) · [客户机测试](../tests/fuser.py) · [POSIX `fuser`](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/fuser.html)

<a id="выполнение-файла-в-текущей-оболочке"></a>

<a id="executing-a-file-in-the-current-shell"></a>

## 在当前 shell 中执行文件

`. file` 在当前 shell 中执行文件中的命令。对变量、工作目录和位置参数的更改在返回后仍然有效。不带 `/` 的名称会在 `PATH` 中搜索。读权限就足够了。例如，`. ./settings.sh` 从当前目录中的文件加载设置。

`return [код]` 终止最近的函数调用或 `.`。不带参数时，它返回当前 `$?`。空文件产生 0。文件内的 `exit` 会终止 shell。最多支持四层嵌套的 `.` 调用。与复合命令和替换结合使用时，适用五层执行级别的共同限制。

`. ./settings.sh < /tmp/input` 重定向将 `/tmp/input` 从文件传递给命令。shell 本身通过单独的描述符读取命令。如果文件无法打开或解析，交互式 shell 会报告错误，非交互式 shell 会退出。[加载文件](src/shell/run/source.rs) · [POSIX.1-2024, dot](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#dot) · [POSIX.1-2024, return](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#return)

<a id="функции-оболочки"></a>

<a id="shell-functions"></a>

## Shell 函数

```sh
show() { cat "$1"; }
show /sample
```

在名称和 `()` 之后，指定一个复合命令。例如，组 `{ ...; }`、子 shell `( ... )` 或条件 `if ... fi`。重定向、here-document 和替换在每次调用时求值。在调用期间，参数变为 `$1`、`$2` 等。`$0` 被保留，调用命令的位置参数在返回时恢复。

函数表与变量分开。`unset -f имя` 删除一个函数。调用用户函数之前的赋值保留在当前 shell 环境中。在子 shell、替换或单独的管道阶段中，更改保留在子进程中。最多 32 个定义共享 8192 字节的存储。最多支持四个活动函数调用，复合命令、`.` 和替换有共同的嵌套限制。[函数执行](src/shell/run/functions.rs) · [POSIX.1-2024, §2.9.5](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_09_05)

<a id="замена-процесса-и-постоянные-перенаправления"></a>

<a id="process-replacement-and-persistent-redirections"></a>

## 进程替换和持久重定向

`exec программа аргументы` 替换当前进程的映像，同时保留 PID 和工作描述符。shell 在 `PATH` 中搜索程序，并将导出的变量和 `exec` 之前的赋值传递给它。例如，`MODE=service exec /bin/server` 启动一个服务而不是 shell。如果找到的文件无法启动，非交互式 shell 以代码 126 退出；如果文件不存在，则以代码 127 退出。

不带程序名时，`exec` 更改 shell 自身的描述符。例如，`exec 3</sample` 打开一个文件，`cat <&3` 从该描述符读取，`exec 3<&-` 关闭它。打开的描述符在启动下一个程序时被继承。如果交互式 `exec` 失败，已执行的重定向仍然有效。终端控制描述符与 stdin 分开保留。[映像替换](src/shell/run/exec.rs) · [POSIX.1-2024, exec](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#exec)

<a id="вычисление-команд-из-аргументов"></a>

<a id="evaluating-commands-from-arguments"></a>

## 从参数求值命令

`eval` 用单个空格连接参数，检查整个结果文本的语法，并在当前 shell 中执行它。参数在调用 `eval` 时和执行生成的文本时按通常规则展开。例如，在 `name=VALUE` 之后，命令 `eval "$name=ready"` 将值 `ready` 赋给变量 `VALUE`。

空输入返回 0。如果生成的文本存在语法错误，其命令不会被执行。`return`、`break` 和 `exit` 在当前调用上下文中起作用。生成的文本受 1024 字节的限制，嵌套调用与复合命令、函数、`.` 和替换共享五层执行级别的共同限制。[eval 实现](src/shell/run/evaluate.rs) · [POSIX.1-2024, eval](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#eval)

<a id="переменные-только-для-чтения"></a>

<a id="read-only-variables"></a>

## 只读变量

`readonly NAME=value` 赋值并保护变量免受后续写入。如果只给出名称，保护会保留变量的当前状态，包括没有值的情况。`export NAME` 可以添加导出属性而不改变值。`readonly -p` 输出带引号的声明，以便在新 shell 中重新读取。

该属性适用于普通赋值和临时赋值、`unset`、`read`、算术替换和 `${NAME:=word}` 替换。它由子 shell 继承。如果 `PWD` 或 `OLDPWD` 受到保护，`cd` 会在更改目录之前报告错误。[变量表](src/shell/variables.rs) · [POSIX.1-2024, readonly](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#readonly)

<a id="разбор-параметров-сценария"></a>

<a id="parsing-script-parameters"></a>

## 解析脚本参数

`getopts optstring name [argument ...]` 解析短选项。默认情况下，它读取脚本的位置参数。字母后的冒号表示必需参数。例如，`getopts ab: option` 解析 `-a`、`-b value` 和 `-bvalue`。选项可以组合，`--` 结束其解析。

```sh
OPTIND=1
while getopts ab: option; do
    case "$option" in
        a) enabled=yes ;;
        b) value=$OPTARG ;;
        '?') exit 2 ;;
    esac
done
shift "$((OPTIND - 1))"
```

解析后，`OPTIND` 指向第一个操作数。显式的 `OPTIND=1` 重新开始解析，包括在选项组中间。选项字符串开头的冒号会禁用对未知选项或缺少参数的诊断，并将有问题的字母放入 `OPTARG`。受保护的结果变量会导致错误 2。[实现](src/shell/getopts.rs) · [POSIX.1-2024, getopts](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/getopts.html)

<a id="позиционные-параметры"></a>

<a id="positional-parameters"></a>

## 位置参数

```sh
sh -c 'test "$#" -eq 2 && cat "$@"' example /sample /other
```

`$0` 包含脚本路径或 `sh -c` 行之后传递的名称。其余参数以 `$1` 等形式可用。对于两位或更多数字，需要花括号，例如 `${10}`。`$#` 包含参数数量。`"$@"` 保留每个参数，包括空参数，而 `"$*"` 用 `IFS` 的第一个字符连接值。未设置 `IFS` 时使用空格，`IFS` 为空时直接拼接。

不带参数的 `set` 命令按 C 区域设置的名称顺序输出已定义的 shell 变量。值会被引号括起，以便 shell 重新读取。输出包括局部变量和导出变量，包括值为空的变量。

短标志 `a`、`C`、`e`、`f`、`n`、`u`、`v` 和 `x` 可以组合。例如，`sh -Cf сценарий` 启用两种模式，而 `set +Cf` 在当前 shell 中禁用它们。

不带选项名称的 `set -o` 和 `set +o` 命令显示 `noclobber`、`noglob`、`noexec`、`pipefail`、`errexit`、`nounset`、`allexport`、`verbose` 和 `xtrace` 的状态。要在同一 shell 中稍后恢复设置，请用 `set +o >/tmp/options` 命令保存它们，然后运行 `. /tmp/options`。

`sh -e сценарий`、`set -e` 和 `set -o errexit` 在命令状态非零时终止 shell。在条件 `if`、`elif`、`while`、`until` 中，在 `&&` 或 `||` 之前，以及在带有 `!` 的管道中，shell 使用该状态控制流程。对于普通管道，会考虑其最终状态，包括 `pipefail` 模式。子 shell 和命令替换在其自身环境中应用此模式。退出时，会执行 `EXIT` 陷阱。`set +e` 禁用该模式。[执行器](src/shell/run.rs) · [客户机检查](../tests/errexit.py) · [POSIX.1-2024 set](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#set)

`sh -u сценарий`、`set -u` 和 `set -o nounset` 将对缺失参数的引用视为展开错误，包括在算术中。允许空值。例如，`${CACHE:-/tmp}` 仍会替换默认值，而 `"$@"` 在没有位置参数时产生空列表。该错误会终止非交互式 shell；在交互式 shell 中，它将控制权返回给提示符。`set +u` 禁用该模式。[参数展开](src/shell/parameters.rs) · [客户机检查](../tests/nounset.py) · [POSIX.1-2024 set](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#set)

`sh -a сценарий`、`set -a` 和 `set -o allexport` 在赋值时将变量添加到子程序的环境中。这适用于 `NAME=value`、替换和算术中的赋值、`for` 循环变量以及由 `read`、`getopts` 和 `cd` 设置的值。`set +a` 禁用后续赋值的自动导出。已设置的导出属性会保留，直到 `unset`。[变量表](src/shell/variables.rs) · [通过 exec 进行客户机检查](../tests/allexport.py) · [POSIX.1-2024 set](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#set)

`sh -v сценарий` 和 `set -o verbose` 在读取源输入时按原样打印，包括注释、行续接和 here-document。`sh -x сценарий` 和 `set -o xtrace` 在执行前打印展开后的命令、赋值和参数。跟踪前缀由 `PS4` 设置，例如 `PS4='[$?] '`。两种模式都写入 shell 的 stderr。`set +v` 和 `set +x` 禁用它们。[跟踪输出](src/shell/run/trace.rs) · [客户机检查](../tests/shell-trace.py) · [POSIX.1-2024 set](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#set)

在运行中的脚本中，`set -n` 或 `set -o noexec` 停止执行并将剩余输入切换到检查模式。[读取脚本](src/shell/run.rs) · [客户机检查](../tests/noexec.py) · [POSIX.1-2024 set](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#set)

`set -- [аргументы]` 替换参数，`shift [n]` 移除前 `n` 个值。没有数字时，`shift` 移除一个值。无效的 shift 会保留参数不变并返回 1。`$$` 包含原始 shell 的 PID，包括在子复合命令中。[参数存储](src/shell/parameters.rs) · [单词解析](src/shell/syntax.rs)

<a id="переменные-и-окружение"></a>

<a id="variables-and-environment"></a>

## 变量和环境

```sh
SOURCE='/sample'
export SOURCE
cat "$SOURCE"
HOME=/tools cd
```

`NAME=value` 在当前 shell 中更改变量值。在普通命令之前，赋值会影响该命令的环境。在特殊内建命令之前，它会在 shell 中保留。`$NAME` 和 `${NAME}` 替换值，`IFS` 设置未加引号替换的分隔符。当前 `LC_CTYPE` 决定 `IFS` 和展开文本中的字符边界。未设置 `IFS` 时，空格、制表符和换行符用作分隔符。赋值展开时不进行字段拆分。

`export NAME` 标记变量以传递给子进程；`export NAME=value` 还会设置值。`export -p` 打印可恢复导出变量的命令。`unset [-v] NAME` 移除值和导出标志。`PATH` 参与程序搜索；`HOME`、`CDPATH`、`PWD` 和 `OLDPWD` 参与 `cd` 的操作。更改存储限制为 48 个条目和 4096 字节。[变量存储](src/shell/variables.rs) · [命令执行](src/shell/run.rs)

<a id="значения-по-умолчанию-и-проверка-параметров"></a>

<a id="default-values-and-parameter-checking"></a>

## 默认值和参数检查

如果变量不存在，`${NAME-word}` 替换为 `word`。当值为空时，`${NAME:-word}` 也会替换它。当变量已设置时，`${NAME+word}` 选择 `word`，而 `${NAME:+word}` 还要求非空值。例如，如果目录未设置或为空，`"${LOG_DIR:-/tmp}"` 使用 `/tmp`。

shell 只求值选中的单词。嵌套参数和引号在其中有效。最多允许 16 层带嵌套单词的运算符。在带有 `-` 和 `+` 且没有外层双引号的形式中，结果根据 `IFS` 拆分，并考虑单词内的引号。[实现](src/shell/syntax/defaults.rs) · [POSIX.1-2024, §2.6.2](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_06_02)

如果变量不存在，`${NAME=word}` 写入展开后的 `word`。`${NAME:=word}` 还会替换空值。存储的值是引号移除之后、字段拆分或路径名展开之前的值。后续替换会立即看到写入的值。管道的子命令、括号组和后台作业会更改其自身环境。在普通命令的前缀中，此类赋值在其临时环境中起作用。

`${NAME?word}` 要求变量已设置，`${NAME:?word}` 还要求非空值。出错时，shell 展开 `word` 并将其打印到 stderr，不进行字段拆分或路径名展开。没有 `word` 时，它打印标准消息。脚本以代码 2 退出；交互式 shell 接受下一条命令。管道子命令或后台作业中的错误会终止其 shell，而父进程继续。

## Here-document

`command <<END` 将后续行直到 `END` 送入标准输入。运算符前的数字选择文件描述符。例如，`cat 3<<END <&3` 通过文件描述符 3 的副本读取正文。在一行有多个运算符时，正文按写入顺序读取。

`<<'END'` 按字面保留正文。未加引号的分隔符允许参数、命令和算术替换。`<<-` 从正文和分隔符行中去除前导制表符。shell 在应用重定向时展开正文。被跳过分支的正文只会被读取。

命令及其正文被放入当前的 1024 字节逻辑命令缓冲区。展开后的正文通过 POSIX 通道传递。[解析](src/shell/syntax/here.rs) · [重定向](src/shell/redirection.rs) · [POSIX.1-2024, §2.7.4](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_07_04)

<a id="подстановка-команд"></a>

<a id="command-substitution"></a>

## 命令替换

`$(commands)` 和反引号形式在子 shell 中运行命令。它继承变量、位置参数和工作目录。例如，`here=$(pwd)` 保留当前目录，`"$(cd /tools; pwd)"` 替换为 `/tools`。对子 shell 目录和变量的更改保持局部。

shell 通过通道捕获 stdout 并移除末尾换行符。内部换行符保留。在双引号外，结果根据 `IFS` 参与拆分和路径名展开。空字节被丢弃。对于没有名称的命令，例如 `value=$(test '')`，其退出代码由最后执行的替换决定。

移除末尾换行符后的结果必须适合 shell 的单词缓冲区。溢出时，shell 排空通道、等待子进程并报告错误。对于嵌套，适用通用解析限制和空闲微内核任务数量。[解析](src/shell/syntax/substitution.rs) · [捕获 stdout](src/shell/run/substitution.rs) · [POSIX.1-2024, §2.6.3](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_06_03)

<a id="арифметическая-подстановка"></a>

<a id="arithmetic-substitution"></a>

## 算术替换

`$((expression))` 求值表达式并替换为十进制数。使用 32 位有符号 `long` DCPU-32。常量可以是十进制、八进制（`010`）和十六进制（`0x10`）。缺失或空变量产生零。已设置变量的值必须是带可选符号的整数常量。

优先级和赋值遵循 C 规则。例如，`$((size += 2 * step))` 更新 `size`。算术分支 `&&`、`||` 和 `?:` 仅在必要时求值。表达式内的替换在求值前展开。赋值在执行 shell 中保留，包括管道和后台作业的独立区域。

无效表达式、除以零和无效移位会在 stderr 上产生诊断和代码 2。加法、减法和乘法以模 2³² 溢出工作。不支持运算符 `++`、`--`、`sizeof` 和逗号。[求值器](src/shell/arithmetic.rs) · [POSIX.1-2024, §2.6.4](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_06_04)

<a id="подстановка-тильды"></a>

<a id="tilde-substitution"></a>

## 波浪号替换

单词开头的 `~` 展开为 `HOME`，而 `~login` 通过 POSIX 服务从客户机 `/etc/passwd` 读取指定用户的主目录。在赋值中，包括 `export NAME=value`，波浪号也会在未加引号的冒号后展开。例如，`PATH=~/bin:~builder/bin:/bin`。替换目录中的空格和模式按字面保留，未加引号的后缀 `~/*.txt` 参与文件匹配。

空的 `HOME` 为单独的 `~` 产生空参数。如果 `HOME` 缺失、名称未知或数据库文件不可用，shell 保留前缀。shell 按块读取数据库。[解析](src/shell/syntax/tilde.rs) · [数据库访问](../user/src/accounts.rs) · [POSIX.1-2024, §2.6.1](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_06_01)

<a id="длина-и-обрезка-параметров"></a>

<a id="parameter-length-and-trimming"></a>

## 参数长度和修剪

`${#NAME}` 按当前 shell 的 `LC_CTYPE` 计算字符数。C 区域设置逐字节计数。使用 UTF-8 时，每个有效字符计一次，无效字节逐一计数。`${NAME#pattern}` 移除最短匹配前缀，`${NAME##pattern}` 移除最长匹配前缀。`${NAME%pattern}` 和 `${NAME%%pattern}` 对后缀应用相同规则。例如，`${path##*/}` 保留路径的最后部分，`${archive%.tar.gz}` 移除指定扩展名。如果没有匹配，值保留。

在 `"${path##*/}"` 中，双引号将结果保持为单个参数，而在模式内 `*` 继续匹配任意字符串。在 `"${path#"$prefix"}"` 中，模式内的引号使值成为 `prefix` 字面量。模式允许嵌套替换，深度最多为 16 个修剪运算符。[实现](src/shell/syntax/substring.rs) · [POSIX.1-2024, §2.6.2](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_06_02)

<a id="подстановка-имён-файлов"></a>

<a id="filename-substitution"></a>

## 文件名替换

```sh
cat /tools/*.txt
for file in /tools/*/report?.txt; do cat "$file"; done
```

完成替换和字词分割后，`sh` 会在命令参数和 `for` 列表中展开 `*`、`?` 及方括号模式。匹配的路径名按 `LC_COLLATE` 排序。`ru_RU.UTF-8` 对每个包含两个或更多匹配项的列表调用一次 `/bin/sort`，并保留文件名的原始字节。已安装的区域设置采用 `localedef` 的排序规则，C 区域设置按字节排序。要匹配名称开头的点，模式必须显式包含该点。如果没有匹配项，shell 会保留原参数。引号和转义会保留字符的字面含义。

shell 和 `glob()` 通过 POSIX 文件客户端使用共享遍历。它一次保持一个目录打开，因此多级替换只需一个空闲文件描述符。[路径遍历](../user/src/glob.rs)

`set -f`、`set -o noglob` 和 `sh -f` 禁用文件名替换。`set +f` 和 `set +o noglob` 再次启用它。重定向中的名称在引号移除和变量替换后保持字面。替换结果适合 shell 现有的大小和参数数量限制。[匹配规则](src/shell/syntax/pattern.rs) · [读取目录](src/shell/pathname.rs) · [POSIX.1‑2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_14_03)

<a id="чтение-строк"></a>

<a id="reading-lines"></a>

## 读取行

```sh
while IFS= read -r line; do
    test "$line" = stop && break
done </sample
```

从终端续接行时，`read` 展开参数 `PS2`，并考虑命令前的临时赋值。

内建命令 `read [-r] [-d delim] var...` 处理来自 stdin 的一个逻辑行。`-r` 保留反斜杠。`-d` 设置单字节分隔符。空参数 `-d ''` 设置 NUL。在交互式 shell 中，从终端续接转义行时伴随提示符 `PS2`。

`IFS` 按当前 `LC_CTYPE` 中的完整字符拆分字段。除非指定 `read -r`，反斜杠会保护下一个分隔字符。最后一个变量接收行的剩余部分，空白分隔符在边缘被修剪。使用空的 `IFS` 时，整行进入第一个变量。如果遇到分隔符，`read` 返回 0；在 EOF 时返回 1，并除其他外分配不带分隔符的剩余部分。反斜杠处理后的行限制为 2048 字节。下一条命令可以从同一文件描述符继续读取。[stdio 适配器](src/shell/run/read.rs) · [字段解析](src/shell/read_fields.rs) · [POSIX.1‑2024](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/read.html)

<a id="проверка-условий"></a>

<a id="condition-testing"></a>

## 条件测试

`test выражение` 和 `[ выражение ]` 对真返回 0，对假返回 1，出错时返回 2。这两个命令都内置于 `sh`。以名称 `/bin/test` 或 `/bin/[` 调用它们会运行一个遵循相同规则的独立程序。

```sh
[ -r /sample ] && cat /sample
test /sample -ef /sample-link && pwd
[ 10 -gt 2 ] || exit 1
```

实现了来自 POSIX.1‑2024 的带 0–4 操作数的形式。字符串比较使用 C 语言环境的字节顺序，整数比较不受机器字长限制。检查 `-r`、`-w` 和 `-x` 使用有效 UID 和 GID。`-h` 和 `-L` 检查链接本身，而其他文件操作会解析它。`-t` 检查描述符是否与终端关联。[表达式规则](src/test_expression.rs) · [POSIX 适配器](src/test_command.rs) · [端到端检查](../tests/programs.py)

<a id="группировка-команд"></a>

<a id="command-grouping"></a>

## 命令分组

```sh
{ pwd; cat /sample; } >/tmp/report
(cd /tmp; cat report)
```

块 `{ ...; }` 在当前 shell 中执行。在 `}` 之前通常放置 `;` 或一个换行符。花括号 `( ... )` 即使对于单个块也会创建子环境。在其中可以更改目录、变量和位置参数，或调用 `exit`，同时保留父级的状态。

闭合符号之后的重定向应用于整个块。两种形式都可用于管道和后台作业。块的状态等于其命令列表的状态。[解析规则](src/shell/syntax/conditional.rs) · [在模拟器上验证](../tests/programs.py)

<a id="условная-команда-if"></a>

<a id="the-if-conditional-command"></a>

## if 条件命令

```sh
if [ -r /sample ]; then
    cat /sample
elif [ -d /sample ]; then
    pwd
else
    exit 1
fi
```

`if` 执行条件列表，然后选择第一个条件成功或 `else` 的分支。命令的状态等于所选分支的状态，如果没有执行任何分支则为 0。shell 首先检查所有分支的语法。在未完成的 `if` 之后，交互模式会显示续行提示符。

单个 `if` 在当前 shell 中执行，因此所选分支内的 `cd` 会更改其目录。在管道或后台中运行时，分支在子进程中执行。`fi` 之后的重定向应用于条件和所选分支。该配置文件允许在单个命令的 1024 字节内最多四层复合命令嵌套。[语法](src/shell/syntax/conditional.rs) · [执行](src/shell/run.rs) · [端到端检查](../tests/programs.py)

<a id="циклы-while-и-until"></a>

<a id="while-and-until-loops"></a>

## while 和 until 循环

`while условие; do тело; done` 在条件状态为零时重复循环体。`until` 在状态非零时重复它。循环的状态等于最后执行的循环体的状态，如果循环体从未运行则为 0。

`break [n]` 终止当前循环或第 `n` 层外层循环。`continue [n]` 重新检查所选循环的条件。这两个命令在条件和循环体中均起作用。如果超出深度，则选择当前执行环境中的最外层循环。在此配置文件中，在循环之外，两个带有效数字的命令都返回 0，而无效操作数给出状态 2。

在交互模式下，Ctrl+C 中断正在运行的循环并返回状态 130。复合命令共享四层嵌套的限制。[语法](src/shell/syntax/conditional.rs) · [执行](src/shell/run.rs) · [终端检查](../tests/shell-jobs.py)

<a id="цикл-for"></a>

<a id="the-for-loop"></a>

## for 循环

```sh
for file do
    cat "$file"
done
```

没有 `in` 时，循环以 `"$@"` 遍历位置参数，保留空值和空格。形式 `for name in word ...; do ...; done` 首先展开列表中的所有单词，然后才逐个将它们赋给变量。对循环体中变量和位置参数的更改在 shell 中生效，但已展开的列表保持不变。空列表返回 0。在其他情况下，结果由最后执行的循环体决定。

`break [n]`、`continue [n]`、`done` 之后的重定向、管道和后台作业均可工作。展开的列表限制为 128 个值和 4096 字节。复合命令的嵌套深度限制为四层。[语法和列表的临时存储](src/shell/syntax/for_loop.rs)

<a id="сопоставление-шаблонов-в-case"></a>

<a id="pattern-matching-in-case"></a>

## case 中的模式匹配

```sh
case "$?" in
    0) pwd ;;
    1|2) exit 1 ;;
    *) exit 2 ;;
esac
```

`case` 选择第一个模式匹配的分支。单个块可以包含多个由 `|` 分隔的模式。操作符 `;;` 结束选择，而 `;&` 在不检查其模式的情况下执行下一个分支。没有匹配时，命令返回 0。在 `esac` 之后可以为整个块指定重定向。

`case`、路径名展开以及前缀和后缀移除使用 shell 中已安装的 `LC_COLLATE` 规则来处理诸如 `[[.ch.]]` 的排序符号和诸如 `[[=a=]]` 的主要等价类。用 `localedef` 编译 locale 后，在 shell 中设置 `LOCPATH` 和 `LC_COLLATE`。引号和反斜杠会保留特殊字符的字面含义。每次展开模式时，shell 按 `LC_ALL`、`LC_CTYPE`、`LANG` 的顺序采用第一个非空值。更改这些变量或 `LOCPATH` 会在当前 shell 中生效。在 UTF-8 中，`?` 匹配一个字符。 [case 语法](src/shell/syntax/case.rs) · [匹配](src/shell/syntax/pattern.rs)

<a id="перенаправления"></a>

<a id="redirections"></a>

## 重定向

`<` 打开输入，`>` 创建或截断文件，`>>` 追加到末尾，`<>` 打开文件用于读写。默认情况下，带 `<` 的操作符指 stdin，带 `>` 的指 stdout。从 0 到 9 的数字可以直接紧邻操作符书写。例如，`2>/tmp/errors` 重定向 stderr，`2>&1` 复制 stdout，`2>&-` 关闭 stderr。可写文件在 [/tmp 卷](../user/README.zh-Hans.md#запись-в-tmp) 上创建。

管道首先分配文件描述符，然后 shell 从左到右应用重定向。对于内置命令，它们在其完成之前生效，包括在出错的情况下。仅由重定向组成的行在子进程中执行。

`set -C` 或 `set -o noclobber` 阻止 `>` 覆盖已存在的常规文件，包括通过符号链接。允许输出到设备和命名管道。`>|` 明确允许覆盖。`set +C` 或 `set +o noclobber` 禁用该禁止。为使保护从脚本的第一条命令起生效，请运行 `sh -C сценарий` 或 `sh -o noclobber сценарий`。[重定向代码](src/shell/redirection.rs)

<a id="как-проследить-конвейер"></a>

<a id="how-to-trace-a-pipeline"></a>

## 如何跟踪管道

默认情况下，管道返回最后阶段的状态。`set -o pipefail` 或 `sh -o pipefail` 选择最右侧未成功阶段的状态。如果所有阶段都成功，结果为零。`set +o pipefail` 恢复原始规则。该设置在管道启动时固定。管道开头未加引号的 `!` 反转结果，将零变为一，将任何非零代码变为零。成功的后台启动立即给出状态 0，其结果可通过 `wait` 获得。[POSIX.1-2024, §2.9.2](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_09_02)

1. [sh 入口点](src/bin/sh.rs) 通过 [启动适配器](src/startup.rs) 接收参数，[解析器](src/shell/syntax.rs) 提取命令和参数。
2. [执行器](src/shell/run.rs) 创建管道，通过 `fork` 启动所有阶段，并关闭其文件描述符副本。在交互模式下，子进程等待直到 [父进程分配组并移交终端](src/shell/foreground.rs)。然后它们通过 `dup2` 重新分配 stdin 和 stdout，应用重定向，并从客户机库调用 `execvp`。
3. [cat](src/bin/cat.rs) 通过 POSIX 服务器读取文件并写入管道。[wc](src/bin/wc.rs) 读取另一端并更新 [计数器](src/count.rs)。微内核通过 `waitpid` 将状态返回给 shell。
4. [作业表](src/shell/jobs.rs) 将每个状态与特定阶段关联。[前台适配器](src/shell/foreground.rs) 在停止后将终端返回给 shell，并在 `fg` 时将其交回。[使用活动终端检查](../tests/shell-jobs.py) 在直接镜像和 9P 镜像上运行相同的管道。

`make -C os check` 在原生 ELF 上检查来自 [programs.py](../tests/programs.py) 的脚本。`make -C os bench-wc` 在直接配置文件和通过 9P 的 root 下，对来自 [ABI 判据](../../docs/abi.zh-Hans.md) 的单个 8 MiB 文件 `wc -l` 运行单个 ELF。每次运行时，该命令检查行数和输出哈希、步数以及整个模拟器运行的时间。
