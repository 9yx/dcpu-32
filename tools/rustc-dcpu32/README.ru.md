[English](README.md) · Русский · [简体中文](README.zh-Hans.md) · [日本語](README.ja.md)

# rustc для DCPU-32

Порт добавляет встроенную цель `dcpu32-unknown-none-elf` в rustc 1.100.0. Внешний модуль LLVM 23.1.6 генерирует код непосредственно внутри rustc. Компилятор определяет `target_arch="dcpu32"`, little-endian, 32-битные указатели, `target_os="none"` и максимальную ширину атомарных операций 32 бита. Соглашение `extern "C"` описано в [ABI DCPU-32](../../docs/abi.ru.md).

## Сборка компилятора

Проверяемый хост — x86_64 Linux. Нужны Python 3, GNU Make, patch, C/C++17, Cargo для хостовых утилит, общая библиотека и инструменты LLVM **23.1.6**. Для bootstrap используются системные инструменты сборки Rust, включая CMake, Ninja и линкер. Bootstrap может загрузить начальный Rust; для автономной сборки укажите `--stage0 /путь/к/установленному/rust-1.99.0`. [Руководство Rust по добавлению целей](https://rustc-dev-guide.rust-lang.org/building/new-target.html)

Выполните из корня репозитория. Скрипт применяет патчи в указанный каталог исходников Rust, поэтому выделите для него отдельную копию. Артефакты сборки по умолчанию находятся в `target/rustc-dcpu32`.

```sh
mkdir -p target/rust-source
curl -fL https://static.rust-lang.org/dist/rustc-1.100.0-src.tar.xz \
    -o target/rust-source/rustc-1.100.0-src.tar.xz
(cd target/rust-source && echo '90dab90b8084eb57c35ae2b1d0b70c8e5138ace6023b22c60a5a400f586f63b2  rustc-1.100.0-src.tar.xz' | sha256sum -c - && tar -xf rustc-1.100.0-src.tar.xz)
export LLVM_CONFIG=llvm-config-23
python3 tools/rustc-dcpu32/build.py target/rust-source/rustc-1.100.0-src
export RUSTC="$PWD/target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc"
"$RUSTC" --print target-list | grep -x dcpu32-unknown-none-elf
"$RUSTC" --print cfg --target dcpu32-unknown-none-elf
```

В sysroot входят хостовая `std` для build-скриптов и proc-macro, гостевые `core`, `alloc` и `compiler_builtins`, а также модуль LLVM, хостовый `dcpu32-ld` и нативный runtime. Компилятор и модуль должны использовать одну общую сборку LLVM 23.1.6. При установке LLVM вне системных каталогов добавьте каталог её разделяемых библиотек в `LD_LIBRARY_PATH`.

## Запуск

`guest-build.py` и цели `make -C os` проверяют актуальность модуля LLVM по исходникам проекта, в том числе если `DCPU32_LLVM_PLUGIN` указывает на `target/llvm-dcpu32/libDCPU32.so`. На время сборки rustc загружает копию модуля по пути с SHA-256. Cargo повторно использует артефакты, пока содержимое модуля совпадает. Другой абсолютный путь в `DCPU32_LLVM_PLUGIN` выбирает заранее собранный модуль. Ошибка сборки или чтения модуля прерывает запуск. Прямой вызов rustc без этой переменной использует модуль, установленный в sysroot.

```sh
tools/rustc-dcpu32/guest-build.py build --release --manifest-path guest/hello/Cargo.toml --bin hello \
    --target dcpu32-unknown-none-elf --target-dir target/guest
target/release/dcpu32 asm examples/handler.s target/handler.bin
target/release/dcpu32 run target/handler.bin 100000 \
    --user target/guest/dcpu32-unknown-none-elf/release/hello --arg --upper --arg rust
```

Ожидаемый вывод — `hello: RUST`. Для получения ассемблера или перемещаемого объекта rustc поддерживает обычные `--emit=asm` и `--emit=obj`. Гостевые программы используют `#![no_std]`, для `alloc` среда предоставляет глобальный аллокатор. Системный интерфейс SDK использует ассемблерный шлюз `SYS`. Встроенный Rust-синтаксис `asm!` для регистров DCPU-32 выходит за текущий профиль. [SDK](../../docs/guest-sdk.ru.md) · [Проверки и ограничения backend](../../docs/llvm.ru.md)
