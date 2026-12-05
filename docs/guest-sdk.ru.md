[English](guest-sdk.md) · Русский · [简体中文](guest-sdk.zh-Hans.md) · [日本語](guest-sdk.ja.md)

# Rust-приложения для DCPU-32

[Гостевой SDK](../guest/sdk/src/lib.rs) предоставляет вход в пользовательскую программу, чтение аргументов командной строки и вызов сервиса микроядра. [Приложение hello](../guest/hello/src/main.rs) использует эти интерфейсы для вывода через UART. Гостевые пакеты имеют отдельный [Cargo workspace](../guest/Cargo.toml) и собираются без сторонних crates.

## Собрать и запустить

Соберите проектный rustc со встроенной целью `dcpu32-unknown-none-elf` и её библиотекой `core`. Переменная `RUSTC` выбирает этот компилятор для Cargo. [Сборка toolchain](../tools/rustc-dcpu32/README.ru.md)

```sh
export RUSTC="$PWD/target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc"
cargo build --release -p dcpu32 -p dcpu32-rust
DCPU32_GUEST_CARGO="$PWD/tools/rustc-dcpu32/guest-build.py" \
    target/release/dcpu32-rust build --manifest-path guest/hello/Cargo.toml \
    --bin hello --output target/hello.elf --target-dir target/guest-build
target/release/dcpu32 asm examples/handler.s target/hello-handler.bin
target/release/dcpu32 run target/hello-handler.bin 3000000 \
    --user target/hello.elf --arg --upper --arg alpha --arg beta
```

В UART поступают байты `hello: ALPHA BETA\n`. Без `--arg --upper` ответ равен `hello: alpha beta\n`. Без дополнительных аргументов программа печатает `hello:\n`. Путь к ELF передаётся в `argv[0]`. В `--manifest-path` указывается манифест **пакета с бинарником**, здесь `guest/hello/Cargo.toml`. Cargo передаёт rustc цель `dcpu32-unknown-none-elf`. Нативный backend и линкер `dcpu32-ld` формируют исполняемый DCPU32-ELF1.

## Своё приложение

Зависимость `dcpu32-guest` задаётся путём к `guest/sdk`. У бинарника есть `#![no_std]`, `#![no_main]` и вызов `entry!`. При самостоятельном размещении Cargo-пакета задайте `panic = "abort"` в профиле release корневого манифеста. Пример:

```rust
#![no_std]
#![no_main]

use dcpu32_guest::{dev, entry, Args};

entry!(app);

fn app(args: &Args<'_>) {
    if let Some(first) = args.get(1) {
        let _ = dev::write(first);
        let _ = dev::write(b"\n");
    }
}
```

Макрос определяет `_start` и обработчик паники. Он получает адрес стартового блока, проверяет версию и передаёт функции безопасный объект `Args`. Метод `get` проверяет индекс, `iter` перечисляет все аргументы. Оба предоставляют байты без завершающего NUL; пустая строка и произвольные байты сохраняются. Пользовательский код может разбирать UTF-8 по собственным правилам. Указатели и время жизни исходных строк обеспечивает загрузчик по [ABI процесса](abi.ru.md). Пример подходит для редакций Rust 2021 и 2024.

Возврат из функции вызывает `dev::halt()`. Обработчик паники пишет `guest panic\n` и останавливает запуск. `dev::write` и `dev::halt` используют именно интерфейс [демонстрационного ядра](../examples/handler.s): сервис 1 выводит младший байт B, сервис 0 завершает исполнение. Вызов `dev::read_byte()` (сервис 2) ждёт байт UART и возвращает его из B; ожидание выполняется инструкцией WFI. [Интерактивная программа VT510](../guest/hello/src/bin/vt510.rs). Профиль `DCPU32-ELF1` допускает другие микроядра с собственными номерами сервисов.

## Обёртка SYS

`unsafe fn syscall(service, endpoint, words: [u32; 4]) -> Reply` принимает номер в EX, endpoint в A и сообщение в B, C, X, Y. Поля результата — знаковый `status` из EX, `endpoint` из A и четыре слова ответа. Гостевой код обязан выполнять требования конкретного сервиса к памяти, если передаёт адреса. SDK передаёт указатель на шесть слов нативной процедуре `__dcpu32_syscall`. Она загружает регистры, выполняет `SYS` и записывает ответ в тот же буфер. Остальные регистры сохраняет ядро.

В приложении `hello` выбор `--upper` определяет адрес функции преобразования байта. Косвенный вызов работает через таблицу указателей в константных данных. Функция обрабатывает аргументы кусками через локальный буфер на стеке. Разделитель хранится в инициализированных записываемых данных. Счётчик напечатанных аргументов в BSS должен начинаться с нуля — от него зависит положение двоеточия. Модульный тест SDK проверяет чтение обычного, пустого и не-UTF-8 аргументов, границу индекса и версию блока:

```sh
cargo test --manifest-path guest/Cargo.toml -p dcpu32-guest
```
