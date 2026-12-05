[English](virtio-gpu.md) · [Русский](virtio-gpu.ru.md) · [简体中文](virtio-gpu.zh-Hans.md) · 日本語

<a id="цветной-экран-virtio-gpu"></a>

<a id="virtio-gpu-color-screen"></a>

# VirtIO-GPU カラースクリーン

ビデオカードは1つの 2560×1440 スクリーンと標準の VirtIO-GPU 2D コマンドを提供する。SDL3 ウィンドウは高ピクセル密度を要求し、リサイズ時にアスペクト比を維持する。ゲストの XRGB8888 形式は 16 777 216 色をエンコードする。各ピクセルは4バイト B、G、R、X を占める。

<a id="запуск"></a>

<a id="running"></a>

## 実行

[ゲスト Rust コンパイラ](../os/README.ja.md#первый-запуск)と SDL3 を準備する。リポジトリのルートから、次を実行する:

```sh
make -C os virtio-gpu
```

[Rust アプリケーション](../os/user/src/bin/virtio-gpu-demo.rs)は8本のストライプとシアンの矩形を描画し、続いて赤いプレーンを表示、移動、削除する。ブートイメージ経由ですべてのピクセルを検証するには、`make -C os virtio-gpu-check` を実行する。Hercules と一緒に実行するには、エミュレータコマンドに `--hgc` を追加する:

```sh
target/sdl3/release/dcpu32 run target/os/virtio-gpu.bin 18446744073709551615 \
  --ram-mib 64 --virtio-gpu --hgc --disk-ro target/os/virtio-gpu.ustar
```

<a id="гостевой-путь"></a>

<a id="guest-path"></a>

## ゲストパス

1. アプリケーションは`sysmem::Collection::create(Constraints::exact(XRGB8888, 2560, 1440, 1), GPU_SCANOUT)`を呼び出します。クライアントはPOSIX経由で`/dev/sysmem-gpu`を開き、作成されたコレクションのパラメータを読み取り、そのファイルを`mmap(MAP_SHARED)`経由で`/dev/sysmem-buffers`からマップします。
2. [9P グラフィックスサービス](../os/user/src/ninep/graphics.rs)は排他的リースを付与し、バッファの所有者を検証する。マイクロカーネルはゼロ化された DMA ページを割り当てる。フレームメモリはアプリケーションとデバイスの両方から同時にアクセス可能である。ディスクリプタキューはグラフィックスドライバからアクセス可能である。
3. `write_range` はマップされたピクセルを更新する。`present(0)` はフレーム全体を公開し、`present_rect(0, x, y, width, height)` は物理ピクセルで矩形を公開する。矩形の場合、制御ファイルプロトコルは 4 コマンドと同じ順序のリトルエンディアンの5つの 32 ビットワードを使用する。
4. [グラフィックスサービス内のドライバ](../os/user/src/bin/platform/virtio_gpu.rs)は VERSION_1 をネゴシエートし、2つのスプリットキューを設定し、ページをリソースにバインドする。表示時に、TRANSFER_TO_HOST_2D と RESOURCE_FLUSH を送信する。[モデル](../crates/virtio-gpu/src/lib.rs)は変更された領域を [SDL3 アダプタ](../src/virtio_monitor.rs)に渡す。完全更新のコストは転送あたり 14,06 MiB のデータであり、高さ 16 行のストライプでは 160 KiB である。

<a id="плоскости-наложения"></a>

<a id="overlay-planes"></a>

## オーバーレイプレーン

プライマリフレームの所有者は `frame.present_overlay(plane, &source, index, src, dst, size, opacity)` を呼び出す。`source` はその通常の Sysmem XRGB8888 コレクションである。`src` はクロップ矩形を最大 512×512 に設定し、`dst` は符号付きの画面上座標、`size` は出力サイズ、`opacity` は 0 から 255 までの不透明度である。`frame.hide_overlay(plane)` を呼び出すとプレーンが削除される。グラフィックスサービスはクロップのみを共有 DMA アップロード領域にコピーし、ビデオカードモデルは最近傍でスケーリングし、スクリーンにクリップする。4つのプレーンは番号 0–3 の順に重なり、カーソルは最上位に残る。

機能ビット 23 と制御コマンド `0x5000` が DCPU-32 拡張を形成する。24 バイトのヘッダの後に 11 個のリトルエンディアンワードが続く。最初にプレーン番号とリソース ID、次に `x, y, width, height` 形式のソース領域と出力領域、最後に不透明度である。ID がゼロの場合はプレーンを削除する。デバイスはコマンドの瞬間にリソース領域のスナップショットを取得するため、ドライバは応答直後にリソースを解放できる。コマンドを繰り返すと一度に1つのプレーンが更新される。元のスクリーンは最後に公開されたプライマリフレームから復元される。[プレーン実装](../crates/virtio-gpu/src/overlay.rs)

<a id="контракт-платы"></a>

<a id="board-contract"></a>

## ボード契約

MMIO v2 はアドレス `0xffff8000` に配置され、DeviceID は 16 である。キュー 0 は制御コマンドを受け付け、キュー 1 はカーソルにサービスする。ベースプロファイルは 2D、1つの出力、ハードウェアカーソル、領域更新を実装する。チャネル深度は 8 ビットであり、VirGL/3D サポートと EDID はアドバタイズされない。完了割り込みはコントローラのビット 6 を使用し、デバイスの InterruptACK 経由で確認応答される。このボードのドライバは QueueNotify の同期的完了を期待し、完了通知を抑制する。

ユーザードライバの場合、ボードはすべての DMA アクセスを物理ウィンドウ 48–64 MiB に対して検証する。マイクロカーネルは共有プールからウィンドウを予約し、最初のページのみをドライバにマップし、フレームページを sysmem 経由で提供できるようにする。ゲストの例は 64 MiB の RAM 向けに設計されており、ブートイメージはウィンドウの開始前に終了しなければならない。スーパーバイザモードで実行する場合、別のドライバがボードの物理 RAM を使用できる。

[OASIS VirtIO-GPU 仕様](https://github.com/oasis-tcs/virtio-spec/blob/master/device-types/gpu/description.tex) · [SDL3 における HiDPI](https://wiki.libsdl.org/SDL3/README-highdpi)
