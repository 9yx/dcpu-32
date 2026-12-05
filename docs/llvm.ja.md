[English](llvm.md) · [Русский](llvm.ru.md) · [简体中文](llvm.zh-Hans.md) · 日本語

<a id="нативный-backend-dcpu-32-для-llvm-2316"></a>

<a id="native-dcpu-32-backend-for-llvm-2316"></a>

# LLVM 23.1.6 用のネイティブ DCPU-32 バックエンド

`libDCPU32.so` モジュールは LLVM に `dcpu32` ターゲットを登録します。`llc` は LLVM IR またはビットコードを受け取り、値を DCPU-32 レジスタに割り当て、DCPU-32 マシンコードを含むアセンブリまたは ELF32 を生成します。オブジェクト間の呼び出しはプロセッサ ABI を使用します。[ABI 仕様](abi.ja.md)

<a id="сборка-и-запуск-приложения-на-rust"></a>

<a id="building-and-running-a-rust-application"></a>

## Rust アプリケーションのビルドと実行

Rust アプリケーションのビルドには、プロジェクト rustc 1.100.0 の組み込み `dcpu32-unknown-none-elf` ターゲットとネイティブ LLVM モジュール **23.1.6** を使用します。まず手順に従ってコンパイラをビルドし、`RUSTC` をエクスポートします。[sysroot のビルド](../tools/rustc-dcpu32/README.ja.md)

```sh
tools/rustc-dcpu32/guest-build.py build --release --manifest-path guest/hello/Cargo.toml --bin hello \
    --target dcpu32-unknown-none-elf --target-dir target/guest
target/release/dcpu32 asm examples/handler.s /tmp/handler.bin
target/release/dcpu32 run /tmp/handler.bin 100000 \
    --user target/guest/dcpu32-unknown-none-elf/release/hello --arg --upper --arg rust
```

ゲストは `hello: RUST` を出力します。`dcpu32-rust build` ドライバは同じ Cargo を使用し、出力ファイル名を選択できます。マニフェストのないソースファイルには、`tools/llvm-dcpu32/build-rust.sh INPUT.rs OUTPUT.elf` ラッパーが利用できます。[アプリケーションのビルド](rust-apps.ja.md)

<a id="интерфейс-llvm"></a>

<a id="llvm-interface"></a>

## LLVM インターフェース

```sh
bin=$("$LLVM_CONFIG" --bindir)
plugin="$PWD/target/llvm-dcpu32/libDCPU32.so"
"$bin/llc" -load "$plugin" -march=dcpu32 -mtriple=dcpu32-unknown-none-elf \
    -O2 -verify-machineinstrs -filetype=obj input.ll -o input.o
LD_PRELOAD="$plugin" "$bin/llvm-mc" -arch=dcpu32 -triple=dcpu32-unknown-none-elf \
    -filetype=obj support.s -o support.o
target/release/dcpu32-rust link app.elf input.o support.o
```

オブジェクトの1つにはグローバルシンボル `_start` が必要です。リストを取得するには、`-filetype=asm` と `-o input.s` を指定します。アーキテクチャは `llc` 上の `-march` または `llvm-mc` 上の `-arch` によって明示的に設定されます。Linux 上の `llvm-mc` 23.1.6 では、モジュールは `LD_PRELOAD` を介してロードされます。標準の LLVM MC ディレクティブにより、セクション、グローバルシンボル、型を記述できます。LLVM MC はすべての 51 ハードウェア DCPU-32 命令、`[SP+16]` メモリ形式、および疑似命令 `LI`、`LA`、`SET`、`JSR`、`RET` を受け入れます。

ターゲットはリトルエンディアンのデータレイアウト `e-m:e-p:32:32-i64:64-n32-S128`、32 ビットポインタ、16 バイトのスタックアライメント、静的アドレッシング、およびスモールコードモデルを使用します。SelectionDAG はネイティブの整数演算、符号付きおよび符号なしロード、分岐、呼び出しを選択します。呼び出しコードはレジスタ保存、スタック引数、64 ビット値用の偶数スロット、可変個数の引数、`sret`、`byval` をサポートします。アライメントされた RAM のアトミック更新には、隣接バイトを保持しながらワードの一部を更新することを含め、`CAS` と `FENCE` が使用されます。ネイティブのアトミックプロファイルは 8、16、32 ビットをカバーします。`float`/`double` の演算および `i64` を含む一部の演算には、DCPU-32 用にビルドされた compiler-rt 関数が必要です。ランタイムには `memcmp`、`bcmp`、`memcpy`、`memmove`、`memset`、`strlen`、および `SYS` ゲートウェイが含まれます。

アセンブリ `memcpy` は、両方のポインタがアライメントされているか、同じプレフィックスの後にアライメントできる場合に、4 つの 32 ビットワードのブロックを移動します。アライメントが異なる場合、反復ごとに 4 バイトをコピーします。`memmove` は前方コピーにこのパスを使用します。これら 2 つの関数では、リンカはランタイムからのフォールバック実装より前に、アプリケーションと `compiler_builtins` からの実装を選択します。[ランタイムコード](../tools/llvm-dcpu32/runtime.s)

大きなバッファの場合、`memset` はアラインされたアドレスまでバイト書き込みで進み、その後 32 バイトのブロックでメモリを埋め、残りを書き込みます。短いバッファはバイト単位で埋められます。長さがゼロの場合、関数は元のポインタを直ちに返します。インストールされたランタイムに `.text.memset` セクションが含まれている場合、標準の Rust リンカは `compiler_builtins` からの弱い `memset` よりもこの実装を優先します。アプリケーションオブジェクトからの強シンボルは優先度を保持します。

マシンテストでは、64 KiB の充填に、起動と結果検証を含めて **22 592** の完了したゲスト命令が必要でした。同じ sysroot からの弱い `memset` は **49 249** 命令を必要としました。削減率は **54,1%** でした。[マシンテスト](../tools/llvm-dcpu32/tests/memset.s) · [検証コマンド](../tools/llvm-dcpu32/tests/check.sh) · [LLVM 契約](https://llvm.org/docs/LangRef.html#llvm-memset-intrinsics)

`memcmp` と `bcmp` は、バッファを単一のバイトプレフィックスでアライメントできる場合、反復ごとに 4 つの 32 ビットワードを比較します。ワード内で最初の不一致があると、`memcmp` は最も低い異なるバイトによって順序を決定します。短いバッファ、ワード境界に対する異なるオフセット、および残りのバイトには、バイト単位の比較が使用されます。`.text.memcmp` セクションがインストールされている場合、標準の Rust リンカは `compiler_builtins` からの弱いバージョンよりこれらの関数を優先します。アプリケーションオブジェクトからの強シンボルは優先度を保持します。

マシンテストでは、64 KiB の等しいバッファを比較するのに、以前のランタイムや sysroot からの弱い `memcmp` では **458 790** だったのに対し、**65 585** の完了したゲスト命令が必要でした。削減率は **85,7%** でした。`bcmp` は同じ命令数で同じテストに合格します。[マシンテスト](../tools/llvm-dcpu32/tests/memcmp.s) · [C コントラクト](https://www.open-std.org/jtc1/sc22/wg14/www/docs/n1570.pdf#page=383)

`llvm.frameaddress(0)` はフレームポインタ `R10` を返し、これは `SP` が動的に変化しても安定したままです。`llvm.returnaddress(0)` はネストされた呼び出しの後でも入力値 `L` を返します。深さがゼロより大きい場合、両方の組み込み関数はヌルポインタを返します。ABI はフレームチェーンを定義しません。[LLVM 契約](https://llvm.org/docs/LangRef.html#llvm-frameaddress-intrinsic) · [マシンテスト](../tools/llvm-dcpu32/tests/machine/frame.ll)

ソースに結び付いた CPU プロファイルには、必要な Rust オブジェクトを `-C debuginfo=2` でビルドし、リンカ `dcpu32-ld` にパラメータ `--profile-symbols` を渡します。これらのパラメータは実行可能ファイルと共有ライブラリで機能します。リンカは DWARF レコードの最終アドレスを計算し、ソース行とインライン呼び出しを `.dcpu.source` セクションに格納します。`.dcpu.unwind` では、フレームアドレスを計算し、DWARF CFI から L および R10 レジスタを復元するための規則を書き込みます。両方のセクションはロード可能セグメントの外側の ELF ファイルに残ります。`--strip-debug` は関数名を保持し、`--strip-all` はプロファイリングテーブルを削除します。[テーブルのビルド](../tools/dcpu32-rust/src/native_link/profile_debug.rs) · [ゲストライブラリの例](../os/tests/bpfprof-symbols.py)

密な `switch` の場合、LLVM は比較ツリーをジャンプテーブルに置き換えることができます。標準のしきい値は 32 分岐で、その後 LLVM は範囲密度を考慮します。`default` に到達可能な場合、LLVM は読み取り前にインデックスをチェックします。範囲内のギャップは `default` につながります。テーブルは読み取り専用セクションに 32 ビットのブロックアドレスを含みます。ロード `LDW` とジャンプ `JALR ZERO` は `L` の戻りアドレスを保持します。関数属性 `"no-jump-tables"="true"` はテーブルを無効にします。[LLVM での範囲チェック](https://raw.githubusercontent.com/llvm/llvm-project/llvmorg-23.1.6/llvm/lib/CodeGen/SelectionDAG/SelectionDAGBuilder.cpp) · [マシンテスト](../tools/llvm-dcpu32/tests/machine/check.py)

`-O2` でのマシンテストでは、ギャップ、負の値、範囲外アクセスを含む 64 個の位置の範囲で、テーブルを無効にした場合の 486 433 ではなく、441 377 の完了したゲスト命令が必要でした。テスト実行全体での削減率は 9,26% でした。このチェックはまた、下位ワードが有効なキーの下位ワードと一致する無効なキーを持つ 64 ビットの `switch` も実行します。

Lean では、範囲チェック、切り捨ての下での受け入れられたインデックスの保持、32 ビット読み取りの境界、および戻りアドレスを書き込まないジャンプが証明されています。[証明とトレース比較](../verification/README.ja.md#проверенные-свойства)

ゲスト Rust sysroot は、`i128`、`u128` と `f32`、`f64` の間の変換、および両方の形式の剰余 `%` を提供します。LLVM モジュールは関数 `compiler_builtins` を選択します。LLVM IR の個別リンクには、`rustc --target dcpu32-unknown-none-elf --print target-libdir` が返すディレクトリからアーカイブ `libcompiler_builtins-*.rlib` を、`runtime.s` からオブジェクトを渡します。Cargo による標準ビルドでは自動的にリンクされます。Rust `as` を介した変換は、最近接偶数丸めと整数範囲の境界での飽和についてチェックされます。剰余チェックには非正規化値とゼロの符号が含まれます。[Rust テスト](../tools/llvm-dcpu32/tests/soft_float.rs) · [LLVM IR リンク](../tools/llvm-dcpu32/tests/check.sh) · [ルールとしての Rust](https://doc.rust-lang.org/reference/expressions/operator-expr.html#numeric-cast)

<a id="перемещаемые-объекты"></a>

<a id="relocatable-objects"></a>

## 再配置可能オブジェクト

静的リンカの入力形式は ELFCLASS32、リトルエンディアン、System V、`ET_REL = 1`、`EM_NONE = 0`、`e_flags = 0x44430101` です。アドレスには、明示的な符号付き加数を持つ `SHT_RELA` レコードが使用されます。S をシンボルアドレス、A を加数、P を修正されるワードのアドレスとします。

| 型 | 番号 | フィールド値 |
|---|---:|---|
| ABS32 | 1 | 完全な 32 ビット S + A |
| PC26 | 2 | 符号付き (S + A − P − 4) / 4 下位 26 ビット |
| PC18 | 3 | 下位 18 ビットで同じ |
| HI22 | 4 | LUI 用の S + A の上位 22 ビット |
| LO10 | 5 | ORI 用の S + A の下位 10 ビット |

PC18 と PC26 では、LLVM アセンブラとリンカはバイトアドレスの差を 2³² を法として計算し、それを符号付き 32 ビット数として解釈します。次に、4 による割り切れ性とワード単位のオフセットの範囲をチェックします。オーバーフロー時には、ビルドはエラーを返します。命令エンコーディングの上位ビットは保持されます。セクションはページアライメントされた RX、R、RW セグメントにマージされます。リンカは、`#[repr(align(...))]` を持つ静的 Rust オブジェクトのページより大きいアライメントを含め、各入力セクションの仮想アドレスでのアライメントを尊重します。BSS テールはプロセスメモリを占有し、`p_memsz` を介して記述されます。ローカルシンボルは自身のオブジェクトに属し、グローバル強定義は弱定義を上書きし、未定義の弱参照はゼロになります。結果は DCPU32-ELF1 ローダの標準検証に合格します。[静的リンカ](../tools/dcpu32-rust/src/native_link.rs)

リンカは `.a` アーカイブと Rust ライブラリ `.rlib` から必要なオブジェクトを抽出し、COMDAT グループの 1 つのコピーを選択し、`--gc-sections` で到達不能なセクションを削除します。プロファイルは静的 ELF 向けに設計されています。PIC、動的リンク、TLS 再配置、例外の巻き戻し、自動ファージャンプはその範囲外です。

<a id="проверка"></a>

<a id="verification"></a>

## 検証

```sh
make -C tools/llvm-dcpu32 check
```

検証では、Rust ツールをビルドし、2つのアセンブラのマシンワードを比較し、`-O0` と `-O2` で LLVM コードと手書きアセンブラの組み合わせを実行し、アトミック、通常および動的スタックフレームをチェックしてから、Rust アプリケーションを実行します。Lean モジュールには、HI22/LO10 および PC18/PC26 の式の証明と、変更されたフィールド外のビットの保持の証明が含まれています。これらは Lean 4.35.0 でコマンド `(cd verification && lake build Dcpu)` を使用してチェックできます。実行可能テストは C++ および Rust の実装をチェックします。[バックエンドテスト](../tools/llvm-dcpu32/tests) · [Lean 検証](../verification/README.ja.md)
