# Нативный backend DCPU-32 для LLVM 23.1.6

Модуль `libDCPU32.so` регистрирует в LLVM цель `dcpu32`. `llc` принимает LLVM IR или bitcode, распределяет значения по регистрам DCPU-32 и генерирует ассемблер либо ELF32 с машинным кодом DCPU-32. Вызовы между объектами используют процессорный ABI. [Спецификация ABI](abi.md)

## Сборка и запуск приложения на Rust

Для проверенной сборки на Linux нужны GNU Make, компилятор C++17, LLVM **23.1.6** с общей библиотекой `libLLVM`, заголовками, `llvm-config`, `llvm-tblgen` и инструментами LLVM. Для гостя проверен Rust 1.90.0 с компонентом `rust-std` для `riscv32im-unknown-none-elf`. При установке через rustup компонент добавляется командой `rustup target add riscv32im-unknown-none-elf --toolchain 1.90.0`. [Релиз LLVM 23.1.6](https://github.com/llvm/llvm-project/releases/tag/llvmorg-23.1.6)

Из корня репозитория выполните команды, указав имя или абсолютный путь к своему `llvm-config`. Переменная `RUSTC` позволяет выбрать установленный гостевой компилятор.

```sh
export LLVM_CONFIG=llvm-config-23
make -C tools/llvm-dcpu32 -j4
cargo build --release --locked -p dcpu32 -p dcpu32-rust
target/release/dcpu32-rust build --manifest-path guest/hello/Cargo.toml --bin hello --output /tmp/hello-native.elf
target/release/dcpu32 asm examples/handler.s /tmp/handler.bin
target/release/dcpu32 run /tmp/handler.bin 100000 --user /tmp/hello-native.elf --arg --upper --arg rust
```

Гость печатает `hello: RUST` с переводом строки. Для собственного проекта укажите Cargo-манифест и имя бинарника. Cargo собирает зависимости и `core` с полным LTO. LLD передаёт программе сборки связанный LLVM bitcode. Драйвер запускает `llc` и линкует его результат с нативным шлюзом `SYS` и базовыми операциями над памятью. Для одиночного файла доступна обёртка `tools/llvm-dcpu32/build-rust.sh INPUT.rs OUTPUT.elf`. Она вызывает тот же драйвер. [Исходник примера](../guest/hello/src/main.rs) · [Сборка на Rust](../tools/llvm-dcpu32/build-rust.sh) · [Runtime](../tools/llvm-dcpu32/runtime.s)

Стандартный `rustc` предоставляет 32-битный frontend-профиль RV32IM и видит `cfg(target_arch = "riscv32")`. На этапе генерации машинного кода используется DCPU-32. Выбирайте переносимый Rust и нативный шлюз SDK. RISC-V inline asm и платформенные интринсики требуют порта. На границах с ручным кодом используйте скаляры и явные указатели либо задавайте `byval`/`sret` в IR по ABI DCPU-32. Rust frontend уже мог преобразовать агрегат согласно своему исходному ABI. [Сборка через Cargo](rust-apps.md)

## Интерфейс LLVM

```sh
bin=$("$LLVM_CONFIG" --bindir)
plugin="$PWD/target/llvm-dcpu32/libDCPU32.so"
"$bin/llc" -load "$plugin" -march=dcpu32 -mtriple=dcpu32-unknown-none-elf \
    -O2 -verify-machineinstrs -filetype=obj input.ll -o input.o
LD_PRELOAD="$plugin" "$bin/llvm-mc" -arch=dcpu32 -triple=dcpu32-unknown-none-elf \
    -filetype=obj support.s -o support.o
target/release/dcpu32-rust link app.elf input.o support.o
```

В одном из объектов нужен глобальный символ `_start`. Чтобы получить листинг, укажите `-filetype=asm` и `-o input.s`. Архитектура задаётся явно через `-march` у `llc` или `-arch` у `llvm-mc`. Для `llvm-mc` 23.1.6 на Linux модуль загружается через `LD_PRELOAD`. Стандартные директивы LLVM MC позволяют описывать секции, глобальные символы и типы. LLVM MC принимает все 51 аппаратную инструкцию DCPU-32, формы памяти `[SP+16]` и псевдокоманды `LI`, `LA`, `SET`, `JSR`, `RET`.

Цель использует little-endian data layout `e-m:e-p:32:32-i64:64-n32-S128`, 32-битные указатели, выравнивание стека 16 байт, статическую адресацию и малую модель кода. SelectionDAG выбирает нативные целочисленные операции, знаковые и беззнаковые загрузки, переходы и вызовы. Код вызова поддерживает сохранение регистров, стековые аргументы, чётные слоты для 64-битных значений, переменное число аргументов, `sret` и `byval`. Для атомарных обновлений выровненной RAM используются `CAS` и `FENCE`, включая обновление части слова с сохранением соседних байтов. Нативный атомарный профиль охватывает 8, 16 и 32 бита. Операции над `float`/`double` и некоторые операции с `i64` требуют функций compiler-rt, собранных для DCPU-32. В состав runtime входят `memcmp`, `bcmp`, `memcpy`, `memmove`, `memset`, `strlen` и шлюз `SYS`.

## Перемещаемые объекты

Формат входа статического линкера — ELFCLASS32, little-endian, System V, `ET_REL = 1`, `EM_NONE = 0`, `e_flags = 0x44430101`. Для адресов используются записи `SHT_RELA` с явным знаковым слагаемым. Пусть S — адрес символа, A — слагаемое, P — адрес исправляемого слова.

| Тип | № | Значение поля |
|---|---:|---|
| ABS32 | 1 | Полное 32-битное S + A |
| PC26 | 2 | Знаковое (S + A − P − 4) / 4 в младших 26 битах |
| PC18 | 3 | То же в младших 18 битах |
| HI22 | 4 | Старшие 22 бита S + A для LUI |
| LO10 | 5 | Младшие 10 бит S + A для ORI |

Линкер проверяет кратность четырём и диапазон относительного перехода. При переполнении сборка возвращает ошибку. Старшие биты кодировки инструкции сохраняются. Секции объединяются в странично выровненные сегменты RX, R и RW. Хвост BSS занимает память процесса и описывается через `p_memsz`. Локальные символы принадлежат своему объекту, глобальное сильное определение замещает слабое, неопределённая слабая ссылка получает ноль. Результат проходит штатную валидацию загрузчика DCPU32-ELF1. [Статический линкер](../tools/dcpu32-rust/src/native_link.rs)

Профиль рассчитан на статические ELF. PIC, динамическая линковка, TLS-релокации, COMDAT, раскрутка исключений и автоматические дальние переходы выходят за него.

## Проверка

```sh
make -C tools/llvm-dcpu32 check
```

Проверка собирает инструменты Rust, сравнивает машинные слова двух ассемблеров, исполняет связку LLVM-кода и ручного ассемблера при `-O0` и `-O2`, проверяет атомики, обычные и динамические кадры стека, затем запускает Rust-приложение. Модуль Lean содержит доказательства формул HI22/LO10 и PC18/PC26 и сохранения битов вне изменяемого поля. Их можно проверить командой `(cd verification && lake build Dcpu)` на Lean 4.35.0. Исполняемые тесты проверяют реализацию на C++ и Rust. [Тесты backend](../tools/llvm-dcpu32/tests) · [Проверка Lean](../verification/README.md)
