[English](architecture.md) · [Русский](architecture.ru.md) · [简体中文](architecture.zh-Hans.md) · 日本語

<a id="архитектура-эмулятора"></a>

<a id="emulator-architecture"></a>

# エミュレータアーキテクチャ

DCPU-32の中心にはアーキテクチャ遷移`Cpu::step`がある。ポート`Bus`を取り、単一CPUの状態を変更する。このコードを含むパッケージは`#![no_std]`でビルドされ、Cargo依存関係を持たない。これにより、テストバスまたは別の物理メモリ実装で制御される仮想ボードで同じISAルールを実行できる。[ドメイン](../crates/domain/src/lib.rs) · [バスポート](../crates/domain/src/ports.rs)

<a id="границы-пакетов"></a>

<a id="package-boundaries"></a>

## パッケージ境界

| パッケージ | 責務 | 許可される直接プロジェクト依存関係 |
|---|---|---|
| `dcpu32-domain` | 命令、ALU、CPU、MMU、例外、物理バス契約 | なし |
| `dcpu32-application` | ステップ、予算までの実行、トレース、ユーザープロセスの初期状態 | `domain` |
| `dcpu32-adapters` | 仮想ボード、RAMとMMIO、ブロックメディア、アセンブラ、ブート準備 | `application`、`domain`、`elf`、`hgc`、`virtio-gpu` |
| `dcpu32-elf` | ELF32の検証と書き込み、開始ブロックの構築 | なし |
| `dcpu32-virtio-gpu` | 2Dリソース、DMAピクセル転送、フレーム表示、カーソル | なし |
| `dcpu32-hgc` | Hercules GB101レジスタと6845、ビデオメモリ、ラスタ、パラレルインターフェース | なし |
| `dcpu32-vt510` | DECモデル、ページ、UART応答、キーエンコーディング | なし |
| `dcpu32-vt510-tty` | ホスト端末での表示と入力 | `vt510`、crossterm |
| `dcpu32-vt510-window` | ビットマップフォント付きのオプションウィンドウ | `vt510`、機能が有効な場合のSDL3 |
| `dcpu32` | CLIビルドエントリポイント、安定したライブラリAPI、エンドツーエンドテスト、測定ベンチ | `adapters`、`application`、`domain`、`vt510`、`vt510-tty`、オプションで`vt510-window`とSDL3 |
| `dcpu32-rust` | ゲストRustプログラムのビルド、ELFリンク、DWARFからのプロファイリングテーブルの準備 | `elf`、`addr2line`、`gimli` |

ドメインとアプリケーション層は`#![no_std]`でビルドされる。ブートエラーテキストには、アプリケーション層は`alloc`を使用する。Cargoは各層を別々にビルドする。例えば、`dcpu32-application`のブートスクリプトのソースは`Bus`にアクセスできるが、このパッケージで`dcpu32_adapters::board::Board`をインポートしても解決されない。アダプタに逆エッジを追加するとサイクルが形成される。リンカとエミュレータは共有ELFパッケージを使用する。ゲストプログラムディレクトリはホストワークスペースから除外される。[ワークスペースマニフェスト](../Cargo.toml)

<a id="исполнение-и-устройства"></a>

<a id="execution-and-devices"></a>

## 実行とデバイス

CLIはイメージを読み取り、ボードを作成し、キャッシュモードを選択する。ディスクイメージには`FileDisk`をアタッチする。順序付けられたリプレイイベント、またはクロックと端末からのイベントは、ゲストステップ境界でボードに配信される。このビルド内では以下の契約が動作する。

`run --block-cache`では、`Cpu::run`メソッドは最大1024個のデコード済みブロック（各32ワード）を使用する。ブロックに入る前に、CPUは実行権限チェック付きで仮想PCを変換する。キャッシュキーはブロック開始の物理アドレスである。フェッチはページに限定され、実行は残りのステップ予算に限定される。エグゼキュータは各命令の前に許可されたIRQをチェックする。`FENCEI`は次回のエントリ前にキャッシュをクリアするようマークする（`step`と`run`を交互に切り替える場合を含む）。両方のパスは共有の命令実装を呼び出す。Cargoフィーチャ`block-cache`はドメイン内の動的メモリ割り当てサポートを追加し、CLIビルドで有効になる。[ブロックエグゼキュータ](../crates/domain/src/cpu/blocks.rs) · [CPU命令](../crates/domain/src/cpu.rs)

1. **入力操作** — `Machine<B>::step`、`run`、`trace_step`。これらは型付きライブラリメソッドとして利用可能である。CLIとテストはそれらを直接呼び出す。トレースは一時的にバスをラップし、同じプロセッサ実行を観察する。[シナリオ](../crates/application/src/runtime.rs)
2. **物理バス** — フェッチとテーブルウォーク用の`Bus::ram_word`、データ用の`read`と`write`、割り込み用の`pending`。CPUは仮想アドレス、パーミッション、アクセス幅をチェックする。バスは副作用の前に物理アドレスとMMIOの有効性をチェックする。[CPU](../crates/domain/src/cpu.rs) · [ボード](../crates/adapters/src/board.rs)
3. **セクタメディア** — ボードアダプタ内のPIOコントローラが使用する別のポート`SectorStore`。メモリ、ファイル、またはテストエラーソースにバインドできる。ファイルアダプタはファイルディスクリプタ、ロック、遅延書き込みを所有する。CLIはセッション終了前に`flush_disk`を呼び出す。[メディアアダプタ](../crates/adapters/src/disk.rs) · [CLIビルド](../src/main.rs)
4. **Hercules GB101** — ボードはMMIOアクセスをカードのポートとVRAMへの操作に変換し、`TICK`をラスタコントローラに渡し、プリンタIRQを受け取る。モニタは強度のフレームを受け取り、SDL3経由で表示する。[カードモデル](../crates/hgc/src/lib.rs) · [SDL3モニタ](../src/hgc_monitor.rs) · [ゲスト契約](hgc.ja.md)

<a id="форматы-и-запуск-пользовательского-процесса"></a>

<a id="formats-and-launching-the-user-process"></a>

## フォーマットとユーザープロセスの起動

アセンブラはテキストをマシンワードに変換し、各命令のフォーマットをドメインISA記述から取得する。デコードルールを変更するには、ドメイン内のその所有者を変更する必要がある。ライブラリとコンパイラの両方が型`dcpu32::isa::Op`を使用できる。[アセンブラ](../crates/adapters/src/assembler.rs) · [ISA](../crates/domain/src/isa.rs)

ELFアダプタはヘッダ、セグメント、仮想範囲、開始ブロック、ページパーミッションを検証する。起動アダプタは結果をメモリ領域、エントリポイント、初期レジスタに変換する。`boot::start`シナリオはロード準備完了のバスの所有権を取り、ポート`BootMemory`経由でページを配置し、`Machine<B>`を作成する。セットアップエラーでは、部分的に準備されたマシンは呼び出し内に残り、破棄される。シナリオにはファイル名、システムクロック、具体的なボードタイプはない。[ELF](../crates/elf/src/lib.rs) · [起動準備](../crates/adapters/src/user.rs) · [ロード](../crates/application/src/boot.rs)

ルートパッケージは以前のモジュール`assembler`、`board`、`cpu`、`elf`、`isa`、`ports`、`runtime`、`user`を再エクスポートする。したがって、依存プログラムは`dcpu32::user::load`を含む以前のパスにアクセスできる。[ファサード](../src/lib.rs)

<a id="проверка-границ"></a>

<a id="boundary-verification"></a>

## 境界検証

ワークスペースルートから実行する

```sh
cargo metadata --locked --offline --format-version 1
python3 scripts/check-architecture.py
cargo tree --workspace --depth 1 --edges normal
cargo test --locked --offline
```

Cargo出力の`resolve.nodes`配列は実際のビルドエッジを示す。デフォルトでは、ファサード、3つの層、ゲストプログラムビルドツール、およびそれらのドキュメントがテストされる。特定のプログラムを実行するには、コマンド`cargo run -p dcpu32`または`cargo run -p dcpu32-rust`で明示的に選択できる。
