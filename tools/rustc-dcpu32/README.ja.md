[English](README.md) · [Русский](README.ru.md) · [简体中文](README.zh-Hans.md) · 日本語

<a id="rustc-для-dcpu-32"></a>

<a id="rustc-for-dcpu-32"></a>

# DCPU-32 用 rustc

このポートは、組み込みターゲット`dcpu32-unknown-none-elf`をrustc1.100.0に追加する。外部LLVMモジュール23.1.6はrustc内部で直接コードを生成する。コンパイラは`target_arch="dcpu32"`、リトルエンディアン、32ビットポインタ、`target_os="none"`、および最大32ビットのアトミック操作幅を定義する。`extern "C"`呼び出し規約は[DCPU-32 ABI](../../docs/abi.ja.md)で説明されている。

<a id="сборка-компилятора"></a>

<a id="building-the-compiler"></a>

## コンパイラのビルド

チェック対象のホストは x86_64 Linux です。Python 3、GNU Make、patch、C/C++17、ホスト ユーティリティ用の Cargo、共有ライブラリ、および LLVM ツール **23.1.6** が必要です。CMake、Ninja、リンカを含むシステム Rust ビルド ツールはブートストラップに使用されます。ブートストラップは初期 Rust をダウンロードする場合があります。オフライン ビルドの場合は `--stage0 /путь/к/установленному/rust-1.99.0` を指定します。[ターゲット追加に関する Rust ガイド](https://rustc-dev-guide.rust-lang.org/building/new-target.html)

リポジトリのルートから実行します。スクリプトは指定された Rust ソース ディレクトリにパッチを適用するため、そのために別のコピーを割り当ててください。ビルド成果物は既定で `target/rustc-dcpu32` に配置されます。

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

sysroot には、ビルド スクリプトと proc-macro 用のホスト `std`、ゲスト `core`、`alloc`、`compiler_builtins`、および LLVM モジュール、ホスト `dcpu32-ld`、ネイティブ ランタイムが含まれます。コンパイラとモジュールは同じ共有 LLVM ビルド 23.1.6 を使用する必要があります。LLVM をシステム ディレクトリ外にインストールする場合は、その共有ライブラリ ディレクトリを `LD_LIBRARY_PATH` に追加します。

<a id="запуск"></a>

<a id="running"></a>

## 実行

`guest-build.py` と `make -C os` ターゲットは、`DCPU32_LLVM_PLUGIN` が `target/llvm-dcpu32/libDCPU32.so` を指す場合を含め、LLVM モジュールがプロジェクト ソースに対して最新であることを確認します。ビルド中、rustc は SHA-256 付きのパスからモジュールのコピーをロードします。Cargo はモジュールの内容が一致する限り成果物を再利用します。`DCPU32_LLVM_PLUGIN` 内の異なる絶対パスは、ビルド済みモジュールを選択します。ビルドまたはモジュール読み取りエラーは実行を中止します。この変数なしで rustc を直接呼び出すと、sysroot にインストールされたモジュールを使用します。

```sh
tools/rustc-dcpu32/guest-build.py build --release --manifest-path guest/hello/Cargo.toml --bin hello \
    --target dcpu32-unknown-none-elf --target-dir target/guest
target/release/dcpu32 asm examples/handler.s target/handler.bin
target/release/dcpu32 run target/handler.bin 100000 \
    --user target/guest/dcpu32-unknown-none-elf/release/hello --arg --upper --arg rust
```

期待される出力は`hello: RUST`である。アセンブリまたは再配置可能オブジェクトを生成するために、rustcは通常の`--emit=asm`および`--emit=obj`をサポートする。ゲストプログラムは`#![no_std]`を使用し、`alloc`には環境がグローバルアロケータを提供する。SDKシステムインターフェースはアセンブリゲートウェイ`SYS`を使用する。DCPU-32レジスタ用の組み込みRust構文`asm!`は現在のプロファイルの範囲外である。[SDK](../../docs/guest-sdk.ja.md) · [バックエンドのチェックと制約](../../docs/llvm.ja.md)
