[English](rust-apps.md) · Русский · [简体中文](rust-apps.zh-Hans.md) · [日本語](rust-apps.ja.md)

# Компиляция Rust для DCPU-32

Проектный rustc 1.100.0 распознаёт `dcpu32-unknown-none-elf` по имени. Приложения используют `#![no_std]`, `core` и при наличии аллокатора `alloc`, собранные для DCPU-32. Условие `#[cfg(target_arch = "dcpu32")]` действует и в приложении, и в его зависимостях. [Сборка компилятора и sysroot](../tools/rustc-dcpu32/README.ru.md)

```sh
export RUSTC="$PWD/target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc"
tools/rustc-dcpu32/guest-build.py build --release --target dcpu32-unknown-none-elf \
    --manifest-path guest/hello/Cargo.toml --bin hello --target-dir target/guest
```

Исполняемый файл находится в `target/guest/dcpu32-unknown-none-elf/release/hello`. Чтобы получить копию по указанному пути, используйте `dcpu32-rust build --manifest-path APP/Cargo.toml --bin NAME --output APP.elf` с переменной `DCPU32_GUEST_CARGO="$PWD/tools/rustc-dcpu32/guest-build.py"`. Rustc генерирует нативный код через LLVM 23.1.6, а `dcpu32-ld` разрешает ссылки между приложением, библиотеками и runtime. Статический ELF загружается в пользовательском режиме. [Соглашения ABI](abi.ru.md) · [Пример с выводом и аргументами](guest-sdk.ru.md)

Хостовые build-скрипты и proc-macro Cargo исполняются на машине разработчика. Для прикладных файлов, процессов и сети нужны службы гостевой ОС. Базовый гостевой SDK предоставляет стартовый блок и системные вызовы демонстрационного ядра.

```sh
make -C tools/llvm-dcpu32 check
```
