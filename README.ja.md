[English](README.md) · [Русский](README.ru.md) · [简体中文](README.zh-Hans.md) · 日本語

# DCPU-32

[DCPU-32 OS](os/README.ja.md) の主な開発対象は ARM64 です。`make -C os arm64-check` で共通マイクロカーネルをテストし、QEMU で起動できます。[Lenovo TB128FU](os/arch/arm64/README.md) と DCPU-32 仮想マシンは Rust のスケジューラと IPC 実装を共有します。

## DCPU-32 仮想マシン

DCPU-32 は、アプリケーションプログラム用の単一プロセッサ 32 ビット仮想マシンであり、Unix ライクなマイクロカーネルである。リポジトリには、エミュレータ、アセンブラ、Rust アプリケーション用 SDK、プロセッサおよび仮想ボード仕様、静的 ELF32 ローダー、Lean 4 による独立した実行可能モデルが含まれる。命令語は 4 バイト長で、ポインタはバイトを指す。DCPU に特徴的なレジスタ名および擬似命令名は保持される。プログラムには DCPU-32 マシンコードが必要である。

ネイティブ Rust および LLVM IR のコンパイルでは、LLVM 23.1.6 用の DCPU-32 バックエンドが利用可能です。[アプリケーションのビルドと実行](docs/llvm.ja.md)

<a id="где-что-находится"></a>

<a id="what-is-where"></a>

## どこに何があるか

| やりたいこと… | ここから始める |
|---|---|
| プログラムを実行する、またはエミュレータコマンドを見る | [初回実行](#первый-запуск) と [CLI](src/main.rs) |
| 命令、MMU、デバイスを理解する | [ISA 仕様](docs/isa.ja.md)、[仮想ボード](docs/platform.ja.md)、[エミュレータのパッケージ境界](docs/architecture.ja.md) |
| Rust でアプリケーションを書く | [ゲスト SDK と例](docs/guest-sdk.ja.md)、[コンパイラのビルド](tools/rustc-dcpu32/README.ja.md) |
| マイクロカーネルを実行する、またはシステムコールを追跡する | [ゲスト OS](os/README.ja.md) |
| アプリケーションのホットな関数とスタックを見つける、またはゲスト POSIX サービスへの呼び出しを数える | [bpfprof](os/programs/src/bin/bpfprof.rs) · [実行と解釈](docs/linux.ja.md#профилирование-приложений) |
| ゲストプロセスから eBPF フィルタをロードする | [ゲスト例](os/user/src/bin/linux-bpf-probe.rs) · [実装と実行](docs/linux.ja.md#ebpf) |
| ゲストで IPv4/TCP をテストする | [ゲスト TCP](os/README.ja.md#гостевой-tcp) |
| ゲストプログラムからファイルの範囲をロックする | [範囲ロック](os/user/README.ja.md#блокировки-диапазонов) |
| ゲストプログラムからバッファのリストを読み書きする | [ベクトル入出力](os/user/README.ja.md#векторный-ввод-и-вывод) |
| Rust のゲストプログラムからバックグラウンドでファイルを読み書きする | [ファイル I/O とキュー](os/README.ja.md#ввод-вывод-и-очереди) |
| 時間を計測する、またはプロセスを一時停止する | [POSIX クロック](os/user/README.ja.md#часы-posix-и-ожидание) |
| ファイルのアクセス時刻または変更時刻を更新する | [ファイルタイムスタンプ](os/user/README.ja.md#временные-метки-файлов) |
| C のゲストプログラムからディレクトリを読む | [ディレクトリストリーム](os/user/README.ja.md#потоки-каталогов-в-c) |
| シンボリックリンク解決付きの絶対パスを取得する | [正規パス](os/user/README.ja.md#канонический-путь) |
| C のゲストプログラムの環境を変更する | [プロセス環境](os/user/README.ja.md#окружение-процесса-в-c) |
| プログラムからゲスト OS の制限を学ぶ | [システム制限](os/user/README.ja.md#пределы-системы) |
| ゲストプログラムの時間を計測する | [time コマンド](os/programs/README.ja.md#измерение-времени-команды) · [C および Rust インターフェース](os/user/README.ja.md#процессорное-время) |
| 子プロセスの結果を待つ | [プロセスの生成と待機](os/user/README.ja.md#создание-процесса-и-ожидание) |
| ファイルシステムを通してプロセス状態を読む | [/proc プロセスディレクトリ](os/README.ja.md#каталог-процессов-proc) |
| 独立したプロセス間でメモリを共有する | [POSIX 名前付き共有メモリ](os/user/README.ja.md#именованная-общая-память-posix) |
| 別のプロセスからのイベントを待つ | [無名セマフォ](os/user/README.ja.md#безымянные-семафоры-posix) · [名前付きセマフォ](os/user/README.ja.md#именованные-семафоры-posix) |
| C でバイト文字列とバッファを扱う | [C 文字列関数](os/user/README.ja.md#строки-и-буферы-c) |
| ゲスト OS でロシア語テキストを順序付ける | [LC_COLLATE](os/user/README.ja.md#сортировка-текста) · [比較モジュール](os/collation/src/lib.rs) |
| ゲストロケールの応答規則を設定する | [localedef の例](os/user/README.ja.md#локали-и-кодировки) · [コンパイラ](os/programs/src/bin/localedef.rs) |
| シグナルを処理し、その発生源を知る | [プロセス内のシグナル](os/user/README.ja.md#сигналы-внутри-процесса) |
| ファイルサーバーを接続する、または OS 名前空間を理解する | [9P ベースの OS アーキテクチャ](os/9p.ja.md) |
| プロセス間でバッファを共有する、または画面にフレームを表示する | [Sysmem、POSIX、9P](os/sysmem.ja.md) |
| OpenType フォントを開き、GDI でテキストを描画する | [Fontations](os/gdi.ja.md#fontations-и-opentype) |
| Hercules 上でベクターシーンをレンダリングする | [Vello CPU](os/gdi.ja.md#векторная-графика-с-vello-cpu) |
| ゲスト Rust で共有ライブラリをロードする | [動的ロード](os/user/README.ja.md#динамическая-загрузка) |
| 擬似端末ペアの生成とバイト交換を追跡する | [擬似端末のエクスポート](os/9p.ja.md#экспорт-псевдотерминалов) |
| exFAT ボリュームでゲスト OS を起動する | [exFAT サーバーとゲスト検証](os/9p.ja.md#корень-exfat) |
| ネットワークツリーを別空間で開き `/net`、AF_NETLINK 経由でルートを変更する | [ゲスト例](os/net/examples/network-route-probe.rs) · [9P ネットワークサーバーによる要求処理](os/net/src/ninep/route.rs) · 実行 `make -C os linux-netlink-check` |
| ローカルソケット経由でプロセス間のデータを転送する | [ストリームソケット](os/user/README.ja.md#локальные-потоковые-сокеты) · [データグラム](os/user/README.ja.md#локальные-датаграммы) · [メッセージ境界接続](os/user/README.ja.md#соединения-с-границами-сообщений) |
| System V キューにおけるメッセージ選択を追跡する | [キュードメインと検証](os/user/README.ja.md#очереди-сообщений-system-v) |
| 優先度によるメッセージ選択を追跡する | [POSIX 名前付きキュー](os/user/README.ja.md#именованные-очереди-posix) |
| System V 操作配列のブロッキングを追跡する | [セマフォセットドメイン](os/user/README.ja.md#наборы-семафоров-system-v) |
| アタッチされた System V セグメントの削除を追跡する | [共有メモリドメイン](os/user/README.ja.md#общая-память-system-v) |
| シェルを実行する、またはゲストユーティリティを書く | [ユーザープログラム](os/programs/README.ja.md) |
| ゲスト端末をクリアまたは初期化する | [tput ユーティリティ](os/programs/README.ja.md#управление-терминалом) |
| ゲストディレクトリを一覧表示する | [ls ユーティリティ](os/programs/README.ja.md#просмотр-каталогов) |
| ファイルを使用しているプロセスを見つける | [fuser ユーティリティ](os/programs/README.ja.md#поиск-процессов-по-файлу) |
| 高精度で式を評価する | [bc ユーティリティ](os/programs/README.ja.md#десятичные-вычисления) |
| ゲストでテキストレコードを処理する | [awk ユーティリティ](os/programs/third-party/one-true-awk/README.md) |
| ゲストでマクロを展開する | [m4 ユーティリティ](os/programs/third-party/openbsd-m4/README.md) |
| ゲストで C パーサーを生成する | [yacc ユーティリティ](os/programs/third-party/openbsd-yacc/README.md) |
| ゲストで C 字句解析器を生成する | [lex ユーティリティ](os/programs/third-party/openbsd-flex/README.md) |
| どのマシン特性が証明されているかを見る | [Lean モデルと証明](verification/README.ja.md) |

<a id="первый-запуск"></a>

<a id="first-launch"></a>

## 初回起動

デフォルトのビルドには Cargo と Rust ≥ 1.89 が必要である。対話型端末は SDL なしで動作する。プロジェクトルートから実行する

```sh
cargo build --release
target/release/dcpu32 asm examples/hello.s /tmp/hello.dcpu
target/release/dcpu32 run /tmp/hello.dcpu
```

対話型端末では、`Hi` がアンバー色の VT510 画面に表示される。HALT 後、Enter を押すと終了する。stdout がリダイレクトされている場合、プログラムはバイト `Hi\n` を出力する。HALT、PC、完了した命令数に関する情報は stderr に出力される。デフォルトでは、ボードは 64 MiB の RAM を取得し、物理アドレス 0 からフラットイメージを実行し、K で開始する。

<a id="пользовательская-программа"></a>

<a id="user-program"></a>

### ユーザープログラム

```sh
target/release/dcpu32 asm examples/handler.s /tmp/handler.dcpu
target/release/dcpu32 asm-elf examples/argv.s /tmp/argv.elf
target/release/dcpu32 elf-info /tmp/argv.elf
target/release/dcpu32 run /tmp/handler.dcpu 100 --user /tmp/argv.elf --arg Q
```

ゲストは文字 `Q` を出力する。プログラムはユーザー MMU を通して `argv[1]` を読む。SYS 命令は `handler.s` からのマシンコードに制御を移し、そのコードは UART にバイトを書き込み、ERET で戻り、2 回目の SYS でマシンを停止する。これら 2 つのサービスの番号は例に属する。独自 OS 用のカーネルは、コマンド `run` で通常のリセットポイントからロードできる。

`--user` パラメータはブートハーネスを有効にする。ABI に従って静的 ELF を検証し、必要な権限のページとゼロ BSS でセグメントをロードし、ユーザースタックを割り当て、起動ブロックを埋め、IRQ を有効にした状態で U に制御を移す。ファイル名は `argv[0]` を形成し、`--arg` と `--env` を繰り返すと引数と環境が追加される。TVEC は物理 RAM 内の渡されたハンドラの開始位置を指し、別のページが K スタックとして機能する。これらの物理フレームはカーネルに属する。コマンド `asm-elf` は VA 0x00400000 に単一の RX セグメントを持つ静的イメージをビルドする。ローダーはマルチセグメントプロファイルイメージも受け付ける。

<a id="приложение-на-rust"></a>

<a id="rust-application"></a>

### Rust アプリケーション

ゲストアプリケーションは、組み込みターゲット `dcpu32-unknown-none-elf` を用いて rustc でビルドされる。まず[コンパイラとゲストコアライブラリ](tools/rustc-dcpu32/README.ja.md)をビルドする。

```sh
export RUSTC="$PWD/target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc"
cargo build --release --workspace --locked
DCPU32_GUEST_CARGO="$PWD/tools/rustc-dcpu32/guest-build.py" \
    target/release/dcpu32-rust build --manifest-path guest/hello/Cargo.toml --bin hello --output /tmp/hello.elf
target/release/dcpu32 asm examples/handler.s /tmp/handler.dcpu
target/release/dcpu32 run /tmp/handler.dcpu 100000 --user /tmp/hello.elf --arg --upper --arg rust
```

ゲストは `hello: RUST` と改行を出力する。[hello ソース](guest/hello/src/main.rs)から独自のパッケージを開始できる。[ビルドとバイナリ互換性の境界](docs/rust-apps.ja.md) · [ゲストライブラリ API](docs/guest-sdk.ja.md)

<a id="терминал-dec-vt510"></a>

<a id="dec-vt510-terminal"></a>

### DEC VT510 端末

`run` コマンドは、stdin と stdout が対話型端末に接続されている場合に VT510 を選択する。割り当てられた TTY を用いて SSH 経由でも動作する。別のアンバー色ウィンドウには、SDL3 開発ライブラリをインストールし、`--features sdl3` でビルドする。どちらの変種も画面、キーボード、DEC 応答の同じモデルを使用する。例のゲストアプリケーションはカーソル位置応答を読み、その後 UART 経由で入力を受け付ける。[実行、操作、VT510 互換性](docs/vt510.ja.md)

<a id="цветной-дисплей-virtio-gpu"></a>

<a id="virtio-gpu-color-display"></a>

### VirtIO-GPU カラーディスプレイ

`make -C os virtio-gpu` はマイクロカーネルをロードし、SDL3 カラーモニタを開く。ゲスト例はプライマリフレームを Sysmem に描画し、POSIX と 9P 経由で別のプレーンを表示する。画面モードは 2560×1440、RGB チャネルあたり 8 ビットである。[実行、プレーン、ゲストドライバ](docs/virtio-gpu.ja.md)

ボードはディスク、キーボードとマウス、サウンド、ホストディレクトリ、Ethernet 用の VirtIO もサポートする。[起動フラグ、POSIX インターフェース、ゲストチェック](docs/virtio-devices.ja.md)

<a id="видеокарта-hercules"></a>

<a id="hercules-video-card"></a>

### Hercules ビデオカード

`--hgc` は Hercules GB101 カードをインストールし、モノクロアンバー色の SDL3 モニタを開く。ゲストプログラムは 6845 を制御し、MMIO 経由でビデオメモリを埋める。カードはテキスト 80×25 またはグラフィックス 720×348 を表示する。[例の実行と HGC レジスタ](docs/hgc.ja.md)

ゲスト `MessageBeep` は `/dev/speaker` 経由でシグナルを送る。USER デモが `--hgc` と利用可能な音声出力デバイスで起動されたときに鳴る。[USER デモの実行](os/win-user.ja.md) · [SDL3 音声アダプタ](src/speaker_audio.rs)

<a id="запуск-и-устройства"></a>

<a id="running-and-devices"></a>

## 実行とデバイス

`dcpu32 --help` はパラメータを一覧表示する。`run` および `trace` コマンドでイメージ名の直後に続く任意の数はステップ制限を設定する（デフォルト 10 百万）。完了した命令と例外エントリは別々のステップとして数えられる。`run` モードでは、制限の枯渇、覚醒されない待機、Fatal はエラーを返し、CPU 状態は stderr に出力される。`trace` モードでは、Fatal を含む最後の状態がトレースデータとして残る。

- `--ram-mib 16` は RAM サイズを MiB で選択する。物理ボードは 16 から 1024 MiB までを受け付ける。Rust API を通しては、この範囲内でページの倍数である任意のサイズが許可される。
- `--vt510` は TTY 内で VT510 を明示的に選択する。`--sdl3` は同名のフィーチャーでビルドされた場合にウィンドウを開く。端末では、`Ctrl+]` がセッションを閉じる。
- `--hgc` は `sdl3` フィーチャーでビルドされた場合に Hercules モニタを選択する。`--hgc-printer NEW_FILE` はパラレルポートのバイトを新しいファイルに保存する。
- `--console` はリアルタイムと stdin からの入力を有効にする。ホストクロックはマイクロ秒単位で TICK を生成し、バイトは UART FIFO に到着する。これにより、WFI 中もタイマーと入力を処理できる。エコーと行入力の設定はホスト端末によって決まる。
- `--events FILE` は外部イベントの決定論的ストリームを設定する。各行は順序境界、種類、10 進値を含み、例えば `0 rx 65` や `12 tick 1000` である。境界 0 は最初の命令に先行する。行はステップ番号で順序付けられ、同じ境界の複数イベントはファイル順に適用される。WFI 後に覚醒するには、イベントが到達した境界で提示されなければならない。リプレイモードでは、時間は TICK によってのみ進む。
- `--disk FILE` と `--disk-ro FILE` は 512 バイトの全セクタからなるファイルをアタッチする。ファイルアダプタは要求に応じてセクタを読み取り、変更されたセクタをセッションが終了するまでメモリに保持する。CLI は変更をファイルにフラッシュし、制限によって停止された場合でも同期結果を検証する。並行読み取りセッションは許可され、書き込みセッションは排他ロックを使用する。ライブラリセッションでは `Board::flush_disk()` を呼び出す。フラッシュエラー時、オブジェクトは再試行のために変更を保持する。ホストの異常終了はディスク保存を中断する可能性がある。
- `--ethernet 127.0.0.1:12000 127.0.0.1:12001` は仮想イーサネット PIO を 2 番目の UDP アドレスのノードに接続する。`cargo test --test ethernet` チェックはゲストイメージを起動し、ローカルノードとフレームを交換する。[イーサネットレジスタ](docs/platform.ja.md#ethernet-pio)
- `run --block-cache` はデコード済みブロックキャッシュを有効にする。例えば `dcpu32 run image.bin 10000000 --block-cache`。ゲスト OS 上でのモードの比較は [エミュレータ測定](docs/performance.ja.md) に記載されている。
- `--no-cache` は TLB とデコードキャッシュを無効にする。`trace IMAGE STEPS` コマンドはアーキテクチャ上の各ステップごとに 1 行を書き出す。34 フィールドの順序は [Lean モデル](verification/README.ja.md) と一致している。マシン比較のため、UART はトレースの stdout に混ぜられない。

<a id="структура"></a>

<a id="structure"></a>

## 構造

| ディレクトリ | 責務 |
|---|---|
| [crates/domain](crates/domain/src) | ISA、CPU、MMU および `Bus` バス契約 |
| [crates/application](crates/application/src) | `BootMemory` ポートを介したマシン実行とプロセスロード |
| [crates/adapters](crates/adapters/src) | ボードとデバイス、ファイルディスクおよびアセンブラ |
| [crates/elf](crates/elf/src/lib.rs) | リンカとローダが共有する ELF32 形式 |
| [crates/adapters/src/ethernet.rs](crates/adapters/src/ethernet.rs) / [src/ethernet.rs](src/ethernet.rs) | イーサネット PIO バッファと外部 UDP トランスポート |
| [os/net/](os/net/src/bin/network-server.rs) | 9P 上のゲスト TCP サービス。起動と検証は [OS ガイド](os/README.ja.md#гостевой-tcp) に記載されている。|
| [crates/virtio-gpu](crates/virtio-gpu/src) / [MMIO トランスポート](crates/adapters/src/virtio_gpu.rs) / [SDL3 ウィンドウ](src/virtio_monitor.rs) | VirtIO-GPU 2D リソース、コマンドキューおよびカラー画面 |
| [crates/hgc](crates/hgc/src) / [src/hgc_monitor.rs](src/hgc_monitor.rs) | Hercules GB101 モデルとアンバー色の SDL3 モニタ |
| [crates/adapters/src/speaker.rs](crates/adapters/src/speaker.rs) / [src/speaker_audio.rs](src/speaker_audio.rs) | ボードのシステムスピーカと SDL3 による音声出力 |
| [crates/vt510](crates/vt510/src) | DEC ストリーミングプロトコル、ページメモリおよびキーエンコーディング |
| [crates/vt510-tty](crates/vt510-tty/src) / [crates/vt510-window](crates/vt510-window/src) | TTY および SDL3 ウィンドウでのターミナルビュー |
| [ゲスト Curses](os/user/src/curses) | POSIX TTY と VT510 を介したテキストウィンドウ · [C API と起動](os/README.ja.md#curses) |
| [src](src) | 具象アダプタからの CLI アセンブリと公開ライブラリファサード |
| [tools/dcpu32-rust](tools/dcpu32-rust) | Cargo プロジェクトのビルドと DCPU-32 マシンコード生成 |
| [guest](guest) | SDK と `hello` アプリケーションを含む別個の Cargo ワークスペース |
| [os/pmgre](os/pmgre/src/lib.rs) | デバイスの色とパレットに対する PMGRE ラスタ操作 |
| [os/gpi](os/gpi/src/lib.rs) | プレゼンテーション空間 OS/2 1.1 · [例、POSIX と 9P を経由するフレームパス、および起動](os/gpi.ja.md) |
| [ネイティブ PM デスクトップ](os/pm-desktop.ja.md) | ゲストの 9P セッション用の5つの GUI ツール。起動は `make -C os pm-desktop`。 |
| [LPT1 への GPI 印刷](os/programs/src/gpi_printer.rs) | POSIX と 9P を介した直接およびバッファ付き IBM 4201 出力 · [HDC のオープンと検証](os/gpi.ja.md#текущее-покрытие) |
| [GPI 印刷キュー](os/programs/src/bin/gpi-spooler.rs) | 準備完了の IBM_Q_STD ジョブ用ユーザーサービス · [起動とゲスト検証](os/gpi.ja.md#служба-очереди-печати) |
| [PMWIN.DLL](os/pmwin.ja.md) | ネイティブ Presentation Manager メッセージキュー · POSIX と 9P を介した DLL ロード · `make -C os pmwin-check` |
| [PMGRE セグメント](os/user/src/ninep/gre_segments.rs) | グラフィックスサービスの共有メモリと PID による割り当て · [ゲスト割り当てシナリオ](os/programs/src/bin/gpi-demo.rs)、起動 `make -C os gpi-check` |
| [os/gdi](os/gdi/src) | 32 ビットコンテキスト、グラフィックスオブジェクトおよびゲストアプリケーションでの GDI ラスタライズ |
| [os/win-user](os/win-user/src) | 32 ビットウィンドウと GDI による再描画 · [USER の起動、プロセス間メッセージおよび 9P を介したクリップボード](os/win-user.ja.md) |
| [os/ne-resources](os/ne-resources/src/lib.rs) | USER 文字列と GDI フォント用の共有 NE リソーステーブル |
| [GDI フォントディレクトリ](os/user/src/ninep/font_session.rs) | `/dev/gdifontctl` と `/dev/gdifonts` を介した共有 NE フォント登録 · [ゲスト起動とシナリオ](os/gdi.ja.md) |
| [os](os/README.ja.md) | マイクロカーネル、POSIX サービス、9P サーバおよび [ゲストプログラムの起動](os/README.ja.md#как-запускается-новая-программа) |
| [procfs 内のファイルディスクリプタと exe](os/user/src/filesystem/proc_links.rs) | `/proc/self/fd` を介した保持中のファイルの再オープン。[ゲスト検証](os/user/src/bin/linux-proc-probe.rs) — `make -C os linux-proc-check`。|
| [9P 経由の cgroups v2](os/user/src/ninep/boot/cgroup.rs) / [スケジューラ](os/kernel/src/scheduler/cgroup.rs) / [ページアカウンティング](os/kernel/src/dcpu32/memory/frames.rs) | `/sys/fs/cgroup` 内の CPU および RAM コントローラ。[2 プロセス検証](os/user/src/bin/linux-cgroup-probe.rs) — `make -C os linux-cgroup-check`。|
| [io_uring](os/user/src/io_uring) / [POSIX サービスキュー](os/user/src/server/io_uring.rs) | sysmem を介した非同期 I/O で、スレッドとプロセス間で共有される。[ゲスト検証](os/user/src/bin/linux-uring-probe.rs) — `make -C os linux-uring-check`。|
| [cgroups v2 コントローラ](os/kernel/src/scheduler/cgroup.rs) / [9P サービス](os/user/src/ninep/boot/cgroup.rs) | `/sys/fs/cgroup` を介したプロセスグループの CPU とメモリの制限。[ゲスト例](os/user/src/bin/linux-cgroup-probe.rs) — `make -C os linux-cgroup-check`。|
| [os/rootfs](os/rootfs/etc) | `/etc` ゲストシェルの標準ディスクのファイル · [初回起動](os/README.ja.md#первый-запуск) |
| [検証](verification/README.ja.md) | 実行可能な Lean モデルと証明済みの性質 |

依存関係の方向は Cargo によって検査される。ポート契約とロード順序は [エミュレータアーキテクチャ](docs/architecture.ja.md) に記載されている。

<a id="проверка"></a>

<a id="verification"></a>

## 検証

```sh
cargo test --workspace --locked
cargo build --workspace --release --locked
(cd verification && lake build)
python3 scripts/conformance.py
make -C tools/llvm-dcpu32 check
cargo bench --bench performance
```

モデルを検査するには、PATH に Lake を含む Lean 4.35.0 が必要であり、トレースを比較するには Python 3.10 以降が必要である。Rust テストとエミュレータの起動は自己完結している。ハーネスはキャッシュを有効および無効にして Lean と Rust を比較し、ASID 切り替え、COW 後の書き込みリプレイ、およびデバイスイベント処理の場合も含む。トレース比較はこのコーパス上での対応関係を確立する。普遍証明の対象は Lean ガイドに列挙されている。

<a id="документация"></a>

<a id="documentation"></a>

## ドキュメント

| ドキュメント | 内容 |
|---|---|
| [ISA 1.0 ドラフト](docs/isa.ja.md) | エンコーディング、MMU、CSR、U/K、精密例外 |
| [ボード](docs/platform.ja.md) | コールドブート、RAM、クロック、UART、セクタ I/O |
| [ABI](docs/abi.ja.md) | ILP32、IPC レジスタ、スタック、引数、プログラム形式 |
| [アセンブラ](docs/assembler.ja.md) | 構文、ラベル、ディレクティブおよびロードアドレス |
| [テストケース](docs/conformance.ja.md) | 形式検証の期待状態と境界 |
| [測定](docs/performance.ja.md) | 方法論、ホスト、検証済み結果およびゲストワークロードの生の所要時間 |

ゲスト OS は静的 ELF をロードし、プロセス、コンソールおよび匿名パイプをサポートする。`make -C os shell` コマンドはアーカイブルートと可変の `/tmp` でシェルを起動し、これらは別個の 9P2000.L サービスによってエクスポートされる。`make -C os exfat-image` プロファイルは可変の exFAT ボリュームを 9P 経由でマウントする。インターフェースは [OS ガイド](os/README.ja.md) に記載されている。

<a id="лицензия"></a>

<a id="license"></a>

## ライセンス

本プロジェクトは [MIT ライセンス](LICENSE) の下で配布されている。
