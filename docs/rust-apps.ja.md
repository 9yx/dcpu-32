[English](rust-apps.md) · [Русский](rust-apps.ru.md) · [简体中文](rust-apps.zh-Hans.md) · 日本語

<a id="компиляция-rust-для-dcpu-32"></a>

<a id="compiling-rust-for-dcpu-32"></a>

# DCPU-32 向けの Rust のコンパイル

プロジェクト rustc 1.100.0 は名前で `dcpu32-unknown-none-elf` を認識する。アプリケーションは `#![no_std]`、`core`、およびアロケータが存在する場合は `alloc` を使用し、これらは DCPU-32 向けにビルドされる。`#[cfg(target_arch = "dcpu32")]` 条件はアプリケーション内でもその依存関係内でも適用される。[コンパイラと sysroot のビルド](../tools/rustc-dcpu32/README.ja.md)

```sh
export RUSTC="$PWD/target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc"
tools/rustc-dcpu32/guest-build.py build --release --target dcpu32-unknown-none-elf \
    --manifest-path guest/hello/Cargo.toml --bin hello --target-dir target/guest
```

実行ファイルは`target/guest/dcpu32-unknown-none-elf/release/hello`にあります。指定されたパスにコピーを取得するには、変数`DCPU32_GUEST_CARGO="$PWD/tools/rustc-dcpu32/guest-build.py"`を指定して`dcpu32-rust build --manifest-path APP/Cargo.toml --bin NAME --output APP.elf`を使用します。RustcはLLVM23.1.6を介してネイティブコードを生成し、`dcpu32-ld`はアプリケーション、ライブラリ、ランタイム間の参照を解決します。静的ELFはユーザーモードでロードされます。[ABIの規約](abi.ja.md) · [出力と引数の例](guest-sdk.ja.md)

ホストのビルドスクリプトと Cargo の proc-macro は開発者のマシン上で実行される。アプリケーションのファイル、プロセス、ネットワーキングにはゲスト OS のサービスが必要である。基本のゲスト SDK はスタートアップブロックとデモカーネルのシステムコールを提供する。

```sh
make -C tools/llvm-dcpu32 check
```
