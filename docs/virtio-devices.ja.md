[English](virtio-devices.md) · [Русский](virtio-devices.ru.md) · [简体中文](virtio-devices.zh-Hans.md) · 日本語

<a id="устройства-virtio-в-dcpu-32"></a>

<a id="virtio-devices-in-dcpu-32"></a>

# DCPU-32 における VirtIO デバイス

ゲスト OS には 64 MiB の RAM を使用する。エミュレータはコマンドラインフラグ `dcpu32 run` でデバイスを接続する。アプリケーションは POSIX ファイルディスクリプタ、ネットワークソケット、sysmem コレクションを扱う。virtio-mmio ドライバはユーザーサービス内で動作する。

| デバイス | ホスト接続 | アプリケーションインターフェース |
|---|---|---|
| ブロックディスク | `--virtio-blk --disk IMAGE` または `--virtio-blk --disk-ro IMAGE` | マウントされたアーカイブまたは exFAT のファイルを POSIX と 9P 経由で扱う。ドライバは連続するセクタをマージし、flush をサポートする。|
| 入力 | `--virtio-input` SDL3 ビルドでは `--virtio-gpu` または `--hgc` とともに | `read` `/dev/input0` から。各レコードはリトルエンディアンのフィールド type (u16)、code (u16)、value (i32) を含む。絶対マウス範囲は X で 0–2559、Y で 0–1439 である。VirtIO-GPU の場合、座標はスケールと SDL ウィンドウのマージンを考慮したゲストの物理ピクセルに対応する。|
| サウンド | `--virtio-snd` SDL3 ビルドでは | 1つの出力、ステレオ PCM S16LE、48 kHz。アプリケーションは `/dev/audio` に書き込むか、`play_pcm(index, offset, length)` メソッドでコレクション範囲を渡す。|
| ホストディレクトリ | `--virtio-9p DIRECTORY` Linux 上で `/proc/self/fd` が利用可能な場合 | `/mnt/host` ファイルサービスを備えたイメージ内で。通常ファイルの読み取り、属性、ディレクトリ一覧が利用可能である。エクスポートは読み取り専用で、シンボリックリンクと特殊ファイルは隠される。|
| イーサネット | `--virtio-net --ethernet LOCAL_ADDR PEER_ADDR` | ネットワークサーバは smoltcp を使用する。ゲストプログラムは POSIX ソケットを使用し、フレームはエミュレータノード間で UDP 経由で送信される。|

<a id="от-приложения-к-устройству"></a>

<a id="from-application-to-device"></a>

## アプリケーションからデバイスまで

[サウンドと入力](../os/user/src/bin/virtio-media-probe.rs)の例は両方の操作を示す。クライアントはマップされた sysmem コレクションに PCM を書き込む。9P 制御コマンドがバッファ番号、オフセット、長さを指定する。サービスは範囲を検証し、データをデバイスキューに渡す。サウンド経路にはキューへのコピーが含まれる。キューが満杯の場合、アプリケーションは `EAGAIN` を受け取り、要求を再試行できる。

[共通ゲストドライバ](../os/user/src/virtio.rs)は、自身に割り当てられた DMA ウィンドウをマイクロカーネル経由で一度マップし、その後リングとデータメモリを再利用する。5つのデバイスはそれぞれ 256 KiB の独自のウィンドウを持つ。[ボードトランスポートモデル](../crates/adapters/src/virtio.rs)は機能をネゴシエートし、ディスクリプタを検証し、完了を報告する。[ウィンドウとレジスタのアドレス](../os/abi/src/vm.rs)はボード ABI によって定義される。

ボードは各デバイスに個別の virtio-mmio v2 ページを提供する。表は物理アドレスと割り込みコントローラのビット番号を一覧する。

| デバイス | DeviceID | MMIO | DMA 開始 | IRQ ビット |
|---|---:|---|---|---:|
| blk | 2 | `0xffff9000` | `0x02c00000` | 7 |
| input | 18 | `0xffffa000` | `0x02c40000` | 8 |
| snd | 25 | `0xffffb000` | `0x02c80000` | 9 |
| 9p | 9 | `0xffffc000` | `0x02cc0000` | 10 |
| net | 1 | `0xffffd000` | `0x02d00000` | 11 |

<a id="гостевые-проверки"></a>

<a id="guest-checks"></a>

## ゲストチェック

リポジトリのルートから、[ゲストコンパイラ](../os/README.ja.md#первый-запуск)を準備した後、次を実行する:

```sh
make -C os virtio-blk-check
make -C os bench-virtio-blk
make -C os virtio-9p-check
make -C os virtio-net-check
make -C os virtio-media-check
make -C os virtio-media-sdl-check
```

ディスクチェックは exFAT を書き込み、ゲストを再起動し、同じイメージを読み取り用に接続したときにデータを検証する。ベンチマークは実行されたゲスト命令数と、PIO と VirtIO 経由の同一読み取りの速度を出力する。9P チェックはテストディレクトリを公開し、ゲストの POSIX 経由でファイルを読み取る。ネットワークチェックはゲストをループバック上の UDP ノードに接続する。マルチメディアチェックはゲストプログラムを起動し、イベントと PCM サンプルを検証する。後者には SDL3 ライブラリが必要であり、ウィンドウとサウンドは SDL テストドライバを使用する。

<a id="стоимость-чтения-диска"></a>

<a id="disk-read-cost"></a>

### ディスク読み取りコスト

実行`bench-virtio-blk`では、ゲストが8196バイトの混合コンテンツを検証し、8 MiB上で`wc -l`を実行しました。表は、ブート全体で実行された命令数を、8 MiBの入力`wc`で割ったものを示しています。

| ゲストプロファイル | PIO、命令/MiB | VirtIO-blk、命令/MiB | 変化 |
|---|---:|---:|---:|
| 直接 POSIX | 11 757 448 | 11 402 993 | −3,01% |
| 9P 経由の POSIX | 17 708 437 | 17 370 079 | −1,91% |

ホスト時間は実行ごとに変動した。ベンチマークはそれを CPU 時間および MiB/s とともに別途出力する。

[VirtIO-GPU カラースクリーン](virtio-gpu.ja.md)には、可視ウィンドウを備えた別の起動例がある。
