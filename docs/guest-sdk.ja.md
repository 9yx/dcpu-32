[English](guest-sdk.md) · [Русский](guest-sdk.ru.md) · [简体中文](guest-sdk.zh-Hans.md) · 日本語

<a id="rust-приложения-для-dcpu-32"></a>

<a id="rust-applications-for-dcpu-32"></a>

# DCPU-32向けRustアプリケーション

[ゲストSDK](../guest/sdk/src/lib.rs)は、ユーザプログラムへのエントリポイント、コマンドライン引数の読み取り、およびマイクロカーネルサービスの呼び出しを提供する。[helloアプリケーション](../guest/hello/src/main.rs)はこれらのインターフェースを使用してUARTを介して出力する。ゲストパッケージは別個の[Cargoワークスペース](../guest/Cargo.toml)を持ち、サードパーティクレートなしでビルドされる。

<a id="собрать-и-запустить"></a>

<a id="build-and-run"></a>

## ビルドと実行

組み込みターゲット`dcpu32-unknown-none-elf`とそのライブラリ`core`でプロジェクトrustcをビルドする。変数`RUSTC`はCargo用にこのコンパイラを選択する。[ツールチェーンビルド](../tools/rustc-dcpu32/README.ja.md)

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

バイト`hello: ALPHA BETA\n`がUARTに到着する。`--arg --upper`なしでは、応答は`hello: alpha beta\n`に等しい。追加の引数なしでは、プログラムは`hello:\n`を出力する。ELFへのパスは`argv[0]`で渡される。`--manifest-path`では、**バイナリを含むパッケージ**のマニフェストが指定され、ここでは`guest/hello/Cargo.toml`である。Cargoはターゲット`dcpu32-unknown-none-elf`をrustcに渡す。ネイティブバックエンドとリンカ`dcpu32-ld`は実行可能なDCPU32-ELF1を生成する。

<a id="своё-приложение"></a>

<a id="your-own-application"></a>

## 独自のアプリケーション

依存関係`dcpu32-guest`は`guest/sdk`へのパスで指定される。バイナリは`#![no_std]`、`#![no_main]`、および呼び出し`entry!`を持つ。Cargoパッケージを独立して配置する場合、ルートマニフェストのリリースプロファイルで`panic = "abort"`を設定する。例：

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

マクロは`_start`とパニックハンドラを定義する。それは開始ブロックのアドレスを受け取り、バージョンを検査し、安全なオブジェクト`Args`を関数に渡す。メソッド`get`はインデックスを検査し、`iter`はすべての引数を列挙する。両方とも末尾NULなしのバイトを提供し、空文字列と任意のバイトは保存される。ユーザコードは独自の規則に従ってUTF-8を解析できる。ソース文字列のポインタとライフタイムは[プロセスABI](abi.ja.md)に従ってローダによって提供される。例はRustエディション2021および2024に適している。

関数から戻ると`dev::halt()`が呼び出される。パニックハンドラは`guest panic\n`を書き込み、実行を停止する。`dev::write`と`dev::halt`は特に[デモカーネル](../examples/handler.s)のインターフェースを使用する：サービス1はBの下位バイトを出力し、サービス0は実行を終了する。呼び出し`dev::read_byte()`（サービス2）はUARTバイトを待ち、それをBから返す。待機はWFI命令によって行われる。[対話型VT510プログラム](../guest/hello/src/bin/vt510.rs)。プロファイル`DCPU32-ELF1`は独自のサービス番号を持つ他のマイクロカーネルを許す。

<a id="обёртка-sys"></a>

<a id="sys-wrapper"></a>

## SYSラッパー

`unsafe fn syscall(service, endpoint, words: [u32; 4]) -> Reply`はEXに番号を、Aにエンドポイントを、B、C、X、Yにメッセージを取る。結果フィールドはEXからの符号付き`status`、Aからの`endpoint`、および4つの応答ワードである。ゲストコードはアドレスを渡す場合、特定のサービスのメモリ要件を満たさなければならない。SDKは6ワードへのポインタをネイティブプロシージャ`__dcpu32_syscall`に渡す。それはレジスタをロードし、`SYS`を実行し、応答を同じバッファに書き込む。残りのレジスタはカーネルによって保存される。

アプリケーション`hello`では、`--upper`の選択がバイト変換関数のアドレスを決定する。間接呼び出しは定数データ内のポインタテーブルを介して動作する。関数はスタック上のローカルバッファを介して引数をチャンク単位で処理する。区切り文字は初期化済み書き込み可能データに格納される。BSS内の出力済み引数のカウンタはゼロから開始しなければならない — コロンの位置はこれに依存する。SDKの単体テストは、通常の引数、空の引数、非UTF-8引数の読み取り、インデックス境界、およびブロックバージョンを検証する：

```sh
cargo test --manifest-path guest/Cargo.toml -p dcpu32-guest
```
