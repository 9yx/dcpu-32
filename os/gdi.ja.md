[English](gdi.md) · [Русский](gdi.ru.md) · [简体中文](gdi.zh-Hans.md) · 日本語

<a id="gdi-в-гостевой-ос-dcpu-32"></a>

<a id="gdi-in-the-dcpu-32-guest-os"></a>

# DCPU-32 ゲスト OS の GDI

`dcpu32-gdi` ライブラリはネイティブの 32 ビットラスタライゼーション API を提供する。参照動作は Windows GDI 1.x、特に調査対象の CompuData OEM リリースである。座標と範囲は符号付き `i32`、色は `u32` ワード内の `COLORREF`（`0x00BBGGRR`）、オブジェクトとコンテキストの型付きハンドルは 32 ビットを占める。ビットマップはアプリケーションが提供するメモリを使用する。

<a id="профиль-hercules"></a>

<a id="hercules-profile"></a>

## Hercules プロファイル

[ゲストツールチェーン](README.ja.md) をビルドし、SDL3 開発ライブラリをインストールする。プロジェクトのルートから実行する

```sh
make -C os graphics
```

イメージは [gdi-demo](programs/src/bin/gdi-demo.rs) を読み込む。例は矩形、線分、楕円領域のフレームを描画し、結果を Hercules ウィンドウに表示する。プロファイルは 40 MiB の RAM を使用するため、`fork` では 32 ビットサーフェスを持つプロセスのコピーに十分なメモリがある。ヘッドレスチェックは同じゲストプログラムを読み込み、可視ピクセルを比較する

```sh
make -C os graphics-check
```

アプリケーションは `DISPLAY` ドライバを選択し、`CreateIC` を介して Hercules 特性を要求し、互換ビットマップを割り当て、オンスクリーンの `CreateDC` を開く。`InternalCreateDC` は特性要求、オンスクリーン出力、およびメモリ内の互換 DC を区別する。ドライバは明示的な初期化データまたは保存されたポートデータを受け取る。特性要求は POSIX と 9P を介してデバイスをチェックする。オンスクリーンコンテキストは `/dev/hgcctl` を介してビデオを有効にし、互換 DC はローカルラスタライゼーションを使用する。線分については、アプリケーションは `/tmp` に名前付きメタファイルを作成し、POSIX を介して読み込み、オンスクリーンビットマップに再生する。[デバイスコンテキスト](gdi/src/device.rs) · [Hercules アダプタ](programs/src/hgc.rs) · [ファイルアダプタ](programs/src/gdi_files.rs)

Hercules のオンスクリーン DC は、ラスタ操作の前に CDMAGDA を介して色を変換する。白は `R + G + B ≥ 382` で選択される。アダプタは画面を 1 ピクセル 1 ビットでパックし、`mmap(MAP_SHARED)` を介して共有 Sysmem ページに書き込み、show コマンドで公開する。フォーマットは 1 フレームあたり正確に 31 320 バイトを含み、90 バイトの連続する 348 行を上端行から下端行まで含む。ビット 7 はバイトの左端ピクセルに対応する。[フレームパッキング](programs/src/hgc.rs)

- グラフィックスプロファイルでは、POSIX サーバーはグラフィックスドライバツリーを `/dev` の下にマウントする。制御ファイル `/dev/sysmem-hgc` は UID 0 の所有者が利用できる。オンスクリーン表示には一度に1つのコレクションのみがアクティブである。
- `/dev/hgcctl` は UID 0 の所有者が書き込み可能で、1バイトのコマンドを受け付ける。`0` と `1` はモードとページを保持したままビデオをオフおよびオンにする。`2` は Hercules をテキストモード 80×25 に戻し、`3` はモード 720×348 と初期ラスタ `0x55` を復元する。表示コレクションが開いている間、モードを変更すると `EBUSY` を返す。テキストモードでは、`/dev/sysmem-hgc` を開くと同じ結果を返す。
- `/dev/gdifontctl` はセッションフォントの追加と削除を受け付け、`/dev/gdifonts` は一貫したスナップショットを提供する。読み込みには完全な NE モジュールと有効なラスタまたはベクターリソースが必要である。書き込みが不完全な場合、閉じると読み込まれた部分は破棄される。複数のプロセスが同時にスナップショットを保持できる。リーダーまたはライターがアクティブな間に変更ストリームを開くと `EBUSY` を返す。[セッションディレクトリ](user/src/ninep/font_session.rs)
- `/dev/lpt1` は Hercules プリンタからのバイトストリームを受け付ける。ストリームが開いている間、2 番目の書き込み側は `EBUSY` を受け取る。サービスはデータを `3BC` に書き込み、`STROBE` を `3BE` に切り替え、`3BD` を介して `BUSY` と `ACK` の解放を待つ。エミュレータパラメータ `--hgc-printer NEW_FILE` はボードが受信したバイトを保持する。[MMIO アダプタ](user/src/bin/hgc-server.rs) · [Hercules GB101 マニュアル](https://www.dosdays.co.uk/media/hercules/hgc/GB101_Owners-Manual_text.pdf)
- グラフィックスサービスは 9P を介してフレームインデックスを受け取る。表示コマンドなしでコレクションを閉じると、可視ページは変更されない。[Sysmem 契約](sysmem.ja.md)
- 分離されたサーバーは、4つの HGC バンク内の隠し VRAM ページに書き込む。完全なフレームを受信した後、ページを切り替える。ローダーはレジスタと VRAM をグラフィックスサーバー専用のユーザー RW/NX としてマップする。マイクロカーネルはこのエンドポイントとの IPC を POSIX ブローカーに許可する。
- `/tmp` はアクティブな tmpfs によって提供され、アーカイブは読み取り用の別個の 9P エクスポートのままである。[9P プロトコル](9p.ja.md) · [グラフィックスエクスポートツリー](user/src/ninep/graphics.rs) · [MMIO アダプタ](user/src/bin/hgc-server.rs) · [ボード](../docs/hgc.ja.md)

<a id="fontations-и-opentype"></a>

<a id="fontations-and-opentype"></a>

## Fontations と OpenType

ゲストアダプタ `dcpu32_programs::opentype::OpenTypeFace` は機能 `fontations` でビルドされます。`open(path, index)` は POSIX と 9P を介してフォントを開き、ファイル内のフェイスを選択します。Skrifa が Unicode 文字をグリフに割り当てて輪郭を取得し、GPI の OpenType レンダラーが Vello CPU でラスタライズします。アダプタは GDI への描画と、現在の `LC_CTYPE` でデコードしたテキストの GPI プレゼンテーション空間への描画に対応します。ゲストテストは GPI を使い、Sysmem を介して Hercules にフレームを出力します。 [GPI OpenType](gpi/src/opentype.rs) · [POSIX](programs/src/opentype.rs)

Vello CPU がラスタライズする前に、Fontations が輪郭をモノクロのピクセルグリッドに合わせます。レイアウトにはフォントの字送り幅を使います。

`make -C os pm-desktop PM_SYSTEM_FONT=/absolute/path/to/font.ttf` で、デスクトップに OpenType システムフォントを用意できます。ゲストのアーカイブでは `/usr/share/fonts/pm-system.ttf` として参照できます。ネイティブ PM アプリはプロセス環境から `LC_CTYPE` を初期化します。標準のプレゼンテーション空間では、ウィンドウのタイトルと WinDrawText がこのフォントを使い、WinDrawText は文字送り幅を行の測定と折り返しにも使います。メニューの配置、クリック判定、描画では、ラベルとショートカットに同じシステムフォントのメトリクスを使います。入力欄では、描画、キャレット、選択範囲、クリック位置の計算に同じ字送り幅を使います。PM メッセージは引き続きバイトオフセットを返します。パスワード欄ではデコードした各文字を一つのマスクグリフとして測定し、描画します。システムフォントがアーカイブにない場合は、内蔵 Hercules フォントを使います。

OpenType システムフォントを含むイメージをビルドすると、12 ピクセルの 1 ビットグリフマスクが `pm-system.masks` に生成されます。各 PM プロセスは対応するマスクを POSIX/9P 経由で容量制限付きのキャッシュに読み込みます。大きなグリフやキャッシュにないグリフは通常どおりラスタライズされます。

このインターフェースはデフォルトのバリエーション値でアウトライングリフを描画する。モノクロカバレッジとグリフごとの個別のアドバンスを使用する。シェーピング、カーニング、バリエーション選択、カラーグリフ、および GDI システムディレクトリへの OpenType 登録には別個の実装が必要である。

```sh
make -C os fontations-check FONT_FILE=/absolute/path/to/NotoSans-Regular.ttf
```

チェックは指定されたファイルをゲスト 9P アーカイブに `/font.ttf` として配置し、`font-demo` がそれを開いて文字列を描画する。ホストテストは可視 Hercules ピクセルをチェックする。[ゲストプログラム](programs/src/bin/font-demo.rs) · [エンドツーエンドテスト](image/tests/fontations.rs)

同じテストは VirtIO-GPU でもデモを起動します。ゲストは GPI のインデックス付きプレゼンテーション空間を XRGB8888 の Sysmem コレクションへ変換し、ハードウェアオーバーレイのプレーン 0 に表示します。ホストはテキストと、プレーンのすぐ外側にある主画面のピクセルを確認します。

<a id="векторная-графика-с-vello-cpu"></a>

<a id="vector-graphics-with-vello-cpu"></a>

## Vello CPU によるベクターグラフィックス

ゲストアプリケーションは `dcpu32-programs` で機能 `vello-cpu` を有効にできる。モジュール `vello` はシーンを構築するための Vello CPU 型を提供し、完成した `Pixmap` をプリマルチプライド RGBA から Hercules 用の MONO1 に変換する。アプリケーションは Sysmem コレクションを介してフレームを出力する。ゲストアーキテクチャには、`libm` と 8 ビットレンダリングを備えたシングルスレッドモード `no_std` が選択される。[Vello CPU](https://docs.rs/vello_cpu/0.4.0/vello_cpu/) · [ゲスト例](programs/src/bin/vello-demo.rs) · [Sysmem](sysmem.ja.md)

```sh
make -C os vello-check
```

このシナリオは`vello-demo`を実行し、Hercules上で曲線の塗りつぶし、図形の重なり、背景を確認する。[エンドツーエンドテスト](image/tests/vello.rs)

<a id="семантика-gdi"></a>

<a id="gdi-semantics"></a>

## GDIセマンティクス

ROP2テーブルはペンと描画先に対する16のブール演算を網羅する。ROP3インデックスはブラシ、ソース、描画先に対する256の演算を符号化する。これは型付きグラフィックスAPIの動作であり、プロセスのメモリに残るビットマップにも適用される。[Microsoft Windows 1.03 プログラマーズリファレンス](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf) · [SDKアップデート](../docs/win1_0/windows-1.03-sdk-update-1986.pdf) · [Microsoft ROP3テーブル](https://learn.microsoft.com/en-us/windows/win32/gdi/ternary-raster-operations)

実装された関数を以下にグループ分けする。状態ワードと座標はアプリケーション側で計算され、フレーム出力呼び出しはファイル空間を経由する。

| グループ| 実装インターフェース|
| --- | --- |
| ビットマップと互換DC | 交換形式1、24、32ビットのCOLORREFサーフェス、または3つのEGAプレーンへの描画。1ビットのHerculesおよびEGA DDBは、パックされたバッファへ直接描画するために利用できる。ビットコピーは正確な部分バイト転送をサポートする。互換ビットマップ、`CreateDiscardableBitmap`でのピクセル退避、選択、ネストロック、DC保存|
| デバイスコンテキスト | 画面上`CreateDC`、描画なしの情報用`CreateIC`、テンプレートによる互換DC、`GetDeviceCaps`、`GetNearestColor`、`DMColorInfo`、ポートパラメータと明示的初期化、ビデオ出力の停止と復元|
| ペンとブラシ | 線分、ポリライン、矩形、多角形用の6つのペンスタイル。1ピクセルストロークはCDMAGDAマスクに従い、クリッピング後および接合部で位相を保持する。太い直線はOEM GDIの方形および丸形キャップを使用する。楕円、角丸矩形、円弧、扇形は物理ペン幅から計算された内側および外側境界を使用する。単色、ハッチ、パターンブラシ、間接作成、`GetObject`、HerculesおよびEGA用`EnumObjects`パレット、標準オブジェクトの選択|
| 座標 | 物理単位を含む8つの`MapMode`、ウィンドウとビューポートの構成、`LPtoDP`と`DPtoLP`、サーフェス上の独立したDC原点、現在位置、線分の相対座標|
| リージョン | 矩形、楕円、多角形リージョン、ブール演算、オフセット、アプリケーションクリッピングと独立した可視領域、別個のスタック`SaveVisRgn`と`RestoreVisRgn`、`FillRgn`、`FrameRgn`、`PaintRgn`、`InvertRgn`、`EqualRgn`、`GetRgnBox` |
| ラスタライズ | `GetPixel`、`SetPixel`、`MoveTo`、`LineTo`、`LineDDA`、`Polyline`、`Rectangle`、`RoundRect`、`Ellipse`、`Arc`、`Pie`、`Polygon`、`FloodFill`、`PatBlt`、`BitBlt`、`StretchBlt`、モード`BLACKONWHITE`、`WHITEONBLACK`、`COLORONCOLOR` |
| フォント | POSIX経由またはバッファからのNE FON読み取り、ラスタおよびベクタFNT1.0、ディレクトリ、提供リソースからの標準Herculesロール、`EnumFonts`、`LOGFONT`によるマッチング、`TextOut`、メトリクスと文字列幅、`GetContinuingTextExtent` |
| メタファイル | ネイティブ32ビットDCは座標変換、ラスタライズパラメータ、矩形、楕円、円弧、扇形、ポリライン、多角形、境界塗りつぶし、クリッピング、リージョン演算、`PatBlt`、`BitBlt`、`StretchBlt`、`SetPixel`、`TextOut`、状態保存、ペン、ブラシ、フォントの選択を記録する。再生時、物理スケールがターゲットDCを決定する。`GetMetaFile`はネイティブ形式とWindows1.01 OEMを読み取り、ファイルバイトのスナップショットを保持し、ハンドル間で転送できるようにする。POSIXアダプタは`rename`を介して完全なファイルを公開する。OEMプレーヤーはこれらの描画操作と、Herculesまたは8色EGAソースによるラスタ転送をサポートする|
| ドライバキュー | `CreatePQ`、`InsertPQ`、`MinPQ`、`ExtractPQ`、`SizePQ`、`DeletePQ`、符号付き32ビットキーと呼び出し側ストレージ|
| ドライバ呼び出し | `WordSet`、`RectStuff`、`ScanLR`、`DMScanLR`、`DMTranspose`、`EnumCallback`、`QueryAbort`、パレット`Escape`。`BRUTE`は型付き`DM*`操作をドライバに渡し、ネイティブアダプタはピクセル座標でビットマップに適用する。[ドライバディスパッチャ](gdi/src/driver_dispatch.rs) |
| 印刷 | ジョブの開始、ページ、短いレコード、オペレータ確認、完了とキャンセル。標準コマンド`Escape`によるジョブとバンドの管理。POSIXアダプタは複数ページのメタファイルを印刷する際にPBMファイル全体を公開する。`GetSpoolJob`はマネージャを登録し、ポートを列挙および更新する。`QueryJob`はディスクリプタを確認し、受け入れ済みまたは保留中の印刷バイトを報告する。[印刷キュー](gdi/src/spool.rs) · [POSIX印刷アダプタ](programs/src/gdi_spool.rs) |

`GSV` は Windows 1.01 OEM の DC 読み取り関数で使用される 15 セレクタを受け付ける。`gsv_selector` は 32 ビット数、色、または符号付き 32 ビット座標のペアを含む `StateValue` を返す。不明なコードに対しては `InvalidParameter` を返す。[GSV セレクタ](gdi/src/dc.rs)

`Death` と `Resurrection` はドライバポートを介してモード変更をトリガーする。`Resurrection` は画面 DC の記述子と設定を保存し、その Hercules ラスタを再初期化して描画を有効にする。モード切り替えと初期 VRAM 値は、Windows 1.01 CompuData OEM の `CDMAGDA.DRV` に対して検証された。[DC ライフサイクル](gdi/src/lifecycle.rs) · [Hercules レジスタ切り替え](user/src/bin/hgc-server.rs)

ペンとブラシは色、ハッチ、8×8ラスタパターンを含めて値でネイティブメタファイルに保存される。フォントについては、`LOGFONT`または標準フォントのロールが記録される。ターゲットDCは自身のカタログからフォントを選択する。元のハンドルはレコードが閉じられた後に解放できる。プレーヤーは呼び出し元DCのペン、ブラシ、フォントを復元し、エラーパスを含めて一時オブジェクトを解放する。

`FillRgn`、`FrameRgn`、`PaintRgn`、`InvertRgn`、`SelectClipRgn`は呼び出し時のリージョン座標を保存する。`FillRgn`と`FrameRgn`は自身のブラシの定義を保存する。交差、除外、クリッピングオフセットは再生時にターゲットDCに適用される。空のクリッピングリージョンとクリッピングリセットは別々に記録される。

ネイティブレコード`BitBlt`と`StretchBlt`は、ソース矩形とビットマップの交差部分のピクセル、およびソースカラーDCの背景色を保存する。古いレコードはデフォルトで白背景を使用する。完全座標はクリッピング中の反転とスケーリングの位相を保持する。自己コピーでは、ソースは再生時にターゲットDCから読み取られる。`play_metafile_with_scratch`は、通常の`stretch_blt`と同様に、スケーリングと反転中の重複領域用のバッファを受け入れる。

Hercules と EGA では、`StretchBlt` は区間境界を丸め、`COLORONCOLOR` は圧縮時に区間の最後のピクセルを取る。モノクロラスタをカラー DC に転送する場合、圧縮モードはまずビットを結合し、次にテキスト色または背景色を選択する。OEM メタファイルは、ソースの逆方向パスのために最初に読み取られたピクセルを保存する。ネイティブのソース矩形は半開境界で定義される。DOSBox-X では、負のソース高さを持つパスの前に外部 DDB を選択すると、18 個のスペースのうち 11 番目の最初の行が変化した。ネイティブパスは他の行と同じ境界計算をそれに適用する。[スケーリングリファレンス](gdi/tests/fixtures/win101-oem-stretch-phase.bin) · [反射付き OEM メタファイル](gdi/tests/fixtures/win101-oem-signed-stretch.met)

負の描画先範囲では、OEMは一時ラスタの除外された上境界からスケーリングを開始する。反転軸では、半区間境界はより小さいオフセットに向かって丸められる。行と列を圧縮または伸長する場合、これは矩形内のサンプリングを変化させる。最後の行または列について、ネイティブラスタの`COLORONCOLOR`は黒のソースピクセルを使用する。等しい符号付きサイズでは、ネイティブコピーはピクセルの相対位置を保持する。[負の描画先範囲のリファレンス](gdi/tests/fixtures/win101-oem-stretch-negative-destination.bin)

カラーDCからモノクロDCへの転送では、スケーリングはソース色で動作する。結果は、ソースDCの背景色と一致する場合に白ビットになる。逆方向の転送では、白と黒のビットはターゲットDCの背景色とテキスト色に置き換えられる。リファレンスでは、`EGAHIRES.DRV`は指定された矩形内のピクセルを比較する。ネイティブレコードはこれらの境界とDCクリッピングによって制限される。[EGAからの転送の54](gdi/tests/fixtures/win101-oem-ega-stretch-to-mono.bin) · [EGAへの転送の9](gdi/tests/fixtures/win101-oem-mono-stretch-to-ega.bin) · [Microsoft Windows 1.03 SDK、pp. 116–119](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf)

OEMメタファイルでは、`06FF`はバンドと区間を持つリージョンを含み、`012D`はインデックスによってオブジェクトを選択する。それがリージョンの場合、クリッピングとして適用される。`FillRgn`と`FrameRgn`は別個のブラシを参照する。テストのメタファイルは、DOSBox-Xの元のWindows1.01 CompuData OEMによって記録され、複合リージョン、フレーム、反転、ペン選択、単色ブラシ、モノクロラスタブラシを含む。[テストメタファイル](gdi/tests/fixtures/win101-oem-region.met)

ラスタブラシレコード`01F9`は行ストライドと1プレーンのサイズを含む。プレーヤーは単一プレーンまたは3プレーンDDBからソース8×8ピクセルを選択する。元のGDIは`EGAHIRES.DRV`ドライバ上でカラーブラシを記録した。直接`PatBlt`と再生は同一のR、G、Bプレーンを生成した。モノクロサーフェスでは、カラーブラシはターゲットDCの背景に関係なく白ピクセルのみを保持する。[カラーブラシを含むOEMメタファイル](gdi/tests/fixtures/win101-oem-ega-pattern.met)

OEM 転送 `0922` と `0B23` は、埋め込まれた単一プレーン Hercules DDB または 8 色 EGA の 3 プレーン DDB を読み取る。R、G、B プレーンは、元の `EGAHIRES.DRV` の `Pixel` と同様に順次続く。コンパクトレコードは自己コピーのためにターゲット DC を使用する。デコーダは読み取りを行データに制限し、最初のピクセルを出力する前にすべてのレコードの構造を検証する。モノクロテストファイルは DOSBox-X の元の GDI によって記録された。カラーテストは、行とプレーンの順序を区別する値で OEM フォーマットに従って組み立てられた。[モノクロテスト](gdi/tests/fixtures/win101-oem-transfer.met) · [カラーテスト](gdi/tests/fixtures/win101-ega-transfer.met)

テキスト付き OEM メタファイルは、`02FB` からの 50 バイトの `LOGFONT`、オブジェクト選択 `012D`、`TextOut`、および区間パラメータ `0108` と `020A` を読み取る。テストファイルは DOSBox-X の元の Windows 1.01 CompuData OEM によって記録された。フォント名終端後のバイトはゼロにされる。宛先は既知のグリフ形状を持つ合成テスト `Probe` を選択する。[テストメタファイル](gdi/tests/fixtures/win101-oem-font.met)

`AddFontResource`はPOSIX経由のNEモジュールへのパス、または`add_font_module`経由の既にロードされたモジュールのバイトを受け入れる。両形式はフォント数を返し、リソースを共有9Pカタログに追加する。アプリケーションは`set_session_font_storage`を介してキャッシュメモリを設定し、起動時および変更後に`refresh_session_fonts`への呼び出しでカタログを更新する。各再登録には`RemoveFontResource`への呼び出しが必要である。最後の削除後、新しい実装はリソースを除外し、選択された論理フォントはオブジェクトが削除されるまでデータを保持する。スタンドアロンFNTは、バッファからのロード用にライブラリAPIを介して利用できる。[ファイルアダプタ](programs/src/gdi_files.rs) · [ゲストシナリオ](programs/src/bin/gdi-demo.rs) · [Microsoft Windows 1.03 SDK、pp. 207–208](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf)

`CreateFont`と`CreateFontIndirect`は、度の10分の1単位で2つの独立した32ビット角度を受け入れる。`escapement`は文字原点線を反時計回りに回転し、`orientation`は各セルの原点を中心にラスタおよびベクタグリフを回転する。出力はDC変換とクリッピングをグリフ、背景、装飾線に適用する。`GetTextExtent`は回転前の文字列長とセル高さを返す。ネイティブおよびOEMメタファイルは両方の角度を保存する。[Microsoft Windows 1.03 SDK、LOGFONT](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf) · [Windows1.01 CompuData OEMからの2角度のレコード](gdi/tests/fixtures/win101-oem-rotated-font.met)

`DMStrBlt` は `BRUTE` 経由でピクセル座標と選択されたフォントを使用する。測定は連続する呼び出しにわたって間隔の分布を継続する。出力はアラインメントの余りを保持し、アラインメントが有効な間はラスタ区切り文字をストロークなしのままにする。呼び出し矩形は DC クリッピングと交差される。空文字列はラスタと状態を変更しない。[ドライバアダプタ](gdi/src/driver_dispatch.rs) · [ゲスト呼び出し](programs/src/bin/gdi-demo.rs)

`DMOutput`は、スキャンライン用の元のCDMAGDAコード4とポリライン用の18を受け入れる。スキャンラインは行番号と右境界を除外した区間を渡す。ポリラインは絶対座標と物理1ピクセルペンを使用する。残りのOEMコードはエラーを返す。型付きアダプタはソフトウェア多角形、矩形、楕円も提供する。[ドライバアダプタ](gdi/src/driver_dispatch.rs)

`DMRealizeObject`はスタイルと色を持つ物理ペン、およびCDMAGDA用に8つのモノクロ行を持つブラシを生成する。実装はパターン位置、ハッチマスク、OEMハーフトーン塗りつぶしを考慮する。`DMOutput`はこれらの値を直接受け入れる。物理オブジェクトのサイズ要求は、CDMAGDAがハードウェアフォントを実装していないため、ペンには8バイト、ブラシには12、フォントには0を返す。[物理オブジェクトとその検証](gdi/src/driver_dispatch.rs)

元の Windows GDI 1.01 CompuData はコード `0400` で `ScaleWindowExt` を記録する。ネイティブプレイヤーはこのコードと `0410` を受け入れ、元の OEM プレイヤーは序数 16 の GDI エクスポート経由でそれを実行する。[コード 0410 のメタファイル](gdi/tests/fixtures/win101-oem-scale-window.met) · [曲線と変換](gdi/tests/fixtures/win101-oem-shapes.met)

`Polygon` と `Polyline` について、OEM は頂点数と符号付き 16 ビット座標のペアを格納する。ネイティブ形式では、カウントと座標はそれぞれ 32 ビットを占める。両形式とも `play_metafile_with_scratch` 経由で `FloodFill` を再現する。バッファは、キュー用にターゲットビットマップのピクセルごとに 1 ワード、訪問マーク用に 32 ピクセルごとに 1 ワードを必要とする。バッファが不足する場合、塗りつぶし自体はピクセルを変更しない。[ポリラインとポリゴン](gdi/tests/fixtures/win101-oem-path.met) · [塗りつぶし](gdi/tests/fixtures/win101-oem-flood.met)

`EnumObjects`と`DMEnumObj`はDCラスタ形式に従ってパレットを選択する。EGAでは、40ペン、成分あたり5レベルを持つ125単色論理ブラシ、48ハッチブラシが列挙される。Herculesでは、10ペンと17ブラシが生成される。ネイティブRGBはこのデフォルト標準ブラシとペンのセットを保持する。EGAの順序は、DOSBox-Xの元の`EGAHIRES.DRV`の各コールバック呼び出しに対して検証される。[OEMオブジェクトレコード](gdi/tests/fixtures/win101-oem-ega-objects.bin)

1ビット面上では、`Ellipse` と `RoundRect` が4つの四分円から細い輪郭を構築する。マスク位相は、Herculesの水平・垂直・対角ステップの物理長を考慮する。計算は不可視の輪郭行をスキップし、クリッピング時および大きな32ビット座標でも位相を保持する。チェックでは、実線・破線・点線ペン、不透明背景、塗りつぶしを、元のWindows 1.01 OEMのピクセルと比較する。[OEM輪郭](gdi/tests/fixtures/win101-oem-curve-outlines.bin) · [OEM塗りつぶしと小サイズ](gdi/tests/fixtures/win101-oem-filled-curves.bin)

1ビット面上の太いペンは、外側のスキャン区間と内側の塗りつぶし区間を使用する。外側輪郭の前の行が内側区間の境界となる。OEMセットは、幅3、4、5のペンについて輪郭と塗りつぶしをチェックする。[太いOEM曲線](gdi/tests/fixtures/win101-oem-wide-curves.bin)

EGAの3プレーン面は、ステップ長38、48、61とマスクビット周期122を使用する。位相基準は、CDMAGDAラスタライザのこれらの定数を用いてWindows 1.01 OEMで記録された。テストはそれをネイティブEGAの各カラープレーンと比較する。ハードウェアプロファイルのないRGBでは、直線セグメントと同様に、1ピクセルがマスクを1ステップ進める。HerculesとEGAでは、ペンなしの塗りつぶしは前の輪郭行の幅を使用する。[EGA位相基準](gdi/tests/fixtures/win101-ega-curve-phase.bin) · [ペンなしのOEM塗りつぶし](gdi/tests/fixtures/win101-oem-null-pen-curves.bin)

`Arc` と `Pie` は、Hercules面とEGA面で外側輪郭区間と内側塗りつぶし区間を使用する。OEMデバイス範囲内では、レイは楕円の最上行に投影され、整数ステップが各行のストローク境界を決定する。区間の選択と順序は走査方向に依存する。400個のHercules図形がWindows 1.01 OEMに対して検証され、ゼロペンでの塗りつぶし、ブラシによるXOR、高さ1または2ピクセルの図形を含む。検証されたケースでは、OEMは`Arc`と`Pie`に対して破線ペンと点線ペンを実線として描画する。範囲外のデバイス座標では、OEMは一般的な32ビット幾何を使用する。[セクタラスタライザ](gdi/src/sector_scanlines.rs) · [OEM斜めセクタ](gdi/tests/fixtures/win101-oem-oblique-sectors.bin) · [OEM太い円弧端](gdi/tests/fixtures/win101-oem-wide-arc-ends.bin)

垂直レイが一致する場合、`Pie` は物理ペンの幅で直径を描画する。偶数幅では、余分な列は中心の左側に位置する。テストは18個のHercules輪郭と3つの塗りつぶしセクタを検証し、直径と輪郭の接合部でのXORが1回だけ適用されることをチェックする。[OEM垂直直径](gdi/tests/fixtures/win101-oem-pie-vertical-diameters.bin)

物理ペン高さが1ピクセルの水平レイが一致する場合、投影の順序によって、完全な輪郭が描画されるか、レイの側の部分のみが描画されるかが決まる。直径`Pie`の半分は隣接する行に位置する。ゼロペンでは、塗りつぶしはこれらのピクセルを空のままにする。テストは52個のHercules図形を検証し、負の座標を持つ楕円を含む。[OEM水平レイ](gdi/tests/fixtures/win101-oem-horizontal-sector-rays.bin)

太いペンの物理高さが奇数の場合、水平直径の上半分は外側楕円区間を使用し、下半分は内側区間を使用する。楕円高さが偶数の場合は、2番目の中央行が生じる。内側区間の計算は、ペンが図形より太い場合、負の水平半径の剰余を保持する。1つのテストが96個のHercules図形を検証し、細い楕円と塗りつぶしセクタを含む。[OEM太い水平レイ](gdi/tests/fixtures/win101-oem-wide-horizontal-rays.bin)

太いペンの物理高さが偶数の場合、水平方向のストローク境界は両方のレイの整数投影に依存する。反射された最下行では、`Pie` が左輪郭端、ストローク、右輪郭端をこの順に生成する。ネイティブパスは、OEM座標範囲内でこれらの区間の丸めとマージを繰り返し、大きなデバイス座標では一般的な32ビット幾何を使用する。テストは216個のHercules図形を検証し、短い走査と完全な走査、ビットマップ端でのクリッピング、ペン太さと直径のさまざまな比率を含む。[偶数ペン高さの基準](gdi/tests/fixtures/win101-oem-even-horizontal-rays.bin)

両方の形式で、`Escape` はコード、長さ、入力バイトを格納する。`play_metafile_with_driver` はそれらをターゲットDCのドライバに渡す。再生中に出力バッファはない。`escape_raw_with_driver` はオプションの出力バッファを伴う直接呼び出しを実行する。組み込みHerculesは固定のCDMAGDAカラーテーブルを実装する。[ドライバポート](gdi/src/escape.rs) · [OEMメタファイル](gdi/tests/fixtures/win101-oem-escape.met)

ネイティブまたはOEMメタファイルの各レコードの前に、`PlayMetaFile` はステータス`0`でターゲットDCの中止プロシージャを呼び出す。可視領域外の点`SetPixel`と開始点`FloodFill`はスキップされ、プレイヤーは次のレコードに進む。中止プロシージャが失敗した場合、再生は`Aborted`を返し、一時オブジェクトを解放し、すでに描画されたピクセルを保持する。印刷アダプタは開いているジョブをキャンセルする。メタファイルハンドルは次の実行に使用できるままである。[プレイヤー](gdi/src/metafile/native.rs) · [クリッピング検証用OEMメタファイル](gdi/tests/fixtures/win101-oem-clipped-drawing.met)

名前付きバリアント`CreateMetaFile`と`CloseMetaFile`は`record_file_metafile`経由で利用できる。POSIXアダプタは描画開始前に同じディレクトリに一時ファイルを開き、DCが正常に閉じられた後、`rename`経由で完全なストリームを公開し、メタファイルハンドルを返す。閉じるのに失敗した場合、一時ファイルは削除され、ターゲットパスのバージョンは保持される。[ファイルアダプタ](programs/src/gdi_files.rs)

`Printer` はプリンタDCを印刷キューに接続する。`STARTDOC` はジョブを開き、`NEWFRAME` は現在のページを終了し、`NEXTBAND` は次のバンドの32ビット座標と、ページ終端での空の矩形を返す。`ENDDOC` はジョブを公開し、`ABORTDOC` はそれをキャンセルする。直接呼び出された場合、`Printer::escape` はページ送信、バッファフラッシュ、またはジョブ終了の前に`SETABORTPROC`プロシージャを考慮する。ページサイズ、印刷オフセット、スケールはプリンタプロファイルによって設定される。[印刷ドライバ](gdi/src/spool/printer.rs) · [Microsoft Windows 1.03 SDK、セクション3.11](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf)

`print_pbm_metafile` はネイティブまたはOEMメタファイルからドキュメントを再生する。`STARTDOC` はラスタを準備し、`NEWFRAME` は設定された高さのバンドでそれを送信し、次のページのためにサーフェスをクリアし、`ENDDOC` はPOSIX経由でファイルを公開する。ページはスライス前に描画されるため、バンド間の折り返しは元のピクセルを保持する。エンコーダは1行分のバッファを必要とする。ページとバンドを自分で管理するアプリケーションは、`Printer::escape`と`write_pbm_page`を使用するか、独自のバイトをドライバに渡す。[ラスタアダプタ](programs/src/gdi_spool.rs) · [PBM形式](https://netpbm.sourceforge.net/doc/pbm.html)

エンドツーエンドテストは、ネイティブおよび元のOEMメタファイルから2ページを印刷し、そのバイトを比較し、キャンセル後および`ENDDOC`なしのストリーム後に公開ファイルが保持されることを検証する。`LPT1:`宛先では、キューはアプリケーション生成のバイトを開いている無名一時ファイルに格納する。`FLUSHOUTPUT` はデータをキューに残し、`ABORTDOC` はそれを解放し、`ENDDOC` は`/dev/lpt1`経由でストリームを送信する。テストはパラレルポートが受信したすべてのバイトを比較し、ジョブ完了前に出力がないことを検証する。[OEM印刷メタファイル](gdi/tests/fixtures/win101-oem-print.met) · [POSIXキューアダプタ](programs/src/gdi_spool.rs)

`CreateBitmap` と `CreateBitmapIndirect` はアプリケーションのバイトバッファにDDBを作成する。前者は整列された行ストライドを計算し、後者は記述子でそれを受け入れる。両方とも、オプションのソースバイトを整列とともにコピーし、幅または高さがゼロの場合、OEMと同様に共有モノクロビットマップ1×1を返す。`BitmapBits`、`GetBitmapBits`、`SetBitmapBits` は最大`stride × height × planes`のプレフィックスを転送する。[形式と転送](gdi/src/objects.rs) · [Microsoft Windows 1.03 SDK、pp. 131–132](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf)

DCは、シングルプレーンHerculesまたは3プレーンEGA DDBに直接描画し、可視ビットのみを変更する。EGAでは、各プレーンはドライバの`ColorInfo`と同様に、対応する色成分の最上位ビットを使用する。互換ビットマップはプレーン数と深度を継承する。[サーフェスアクセス](gdi/src/surface.rs)

Windows 1.01 CompuData OEM のすべての 176 名前付きエクスポートは、[エクスポートテーブル](gdi-exports.tsv)内に 32 ビット型のエントリポイントを持つ。`PlayMetaFile` は、3.2 SDK テーブルからの 44 操作に対応する OEM 形式のコマンドを、デバイスポート経由の `Escape` を含めて再生する。デコーダは出力前にレコード境界とオブジェクト参照を検証する。サポートされる OEM マークアップは 14 バイトのヘッダーと 16 ビットのレコード長を使用する。[プレイヤー](gdi/src/metafile/legacy_playback.rs) · [Microsoft Windows 1.03 SDK、セクション 3.10](../docs/win1_0/windows-1.03-sdk-prgref-1986.pdf)

`InquireVisRgn` はDCが所有するリージョンのハンドルを返す。`SelectVisRgn` は内容を現在のオブジェクトにコピーし、そのハンドルを保存する。`SaveVisRgn` は一時コピーをインストールし、`RestoreVisRgn` は前のハンドルを復元してコピーを解放する。リージョンは通常のリージョン操作でアクセスできる。その寿命はDCによって管理される。

`UnrealizeObject` は、空きの非標準ブラシの記憶されたパターン位相をリセットする。次のブラシ選択またはリージョン塗りつぶしは、DCで設定されたパターン原点を使用する。Herculesでは、原点はサーフェス座標で指定され、ハッチングは`CDMAGDA.DRV`マスクを使用し、物理背景色ごとに別々の位相を記憶する。`SetBkColor` は、物理色が変化したときに選択されたハッチブラシの位相を切り替える。

`SetEnvironment` は、SDK契約に従い、書き込まれたバイト数または削除時に`-1`を返す。OEMは成功フラグを返していた。

`CreateDiscardableBitmap` は、指定されたDCの形式でDDBを作成する。バッファが不足している場合、アプリケーションは`reclaim_packed_bitmap_storage`経由で適切なストレージを要求する。選択されたビットマップと、保存またはロックされたDCからの参照はメモリを保持する。退避後、選択、ビット読み取り、および`GetObject`は、OEMと同様にエラーを返す。ネイティブ`DeleteObject`は退避されたオブジェクトのレコードを解放し、これに対してWindows 1.01 OEMはゼロを返していた。[ビットマップライフサイクル](gdi/src/object_lifecycle.rs) · [印刷を伴うゲストチェック](programs/src/bin/gdi-demo.rs)

`GDIInitApp` は `LMEM_MOVEABLE | LMEM_ZEROINIT` フラグで 4096 バイトを要求し、成功時にそのブロックを直ちに解放する。これは OEM の 152 エクスポートと同様である。ゲストの例は、メモリ不足、ブロックのゼロ埋め、および Hercules 出力前のバッファ再利用をテストする。[エクスポート](gdi/src/call_frame.rs) · [ゲスト起動](programs/src/bin/gdi-demo.rs)

ライブラリは最大8個のDCと、複合リージョンあたり最大320個の矩形をサポートする。例では、リージョンテーブルとクリッピングコピーがゲストのスタックを占有しないように、`Gdi`のインスタンスをゲストの静的メモリに格納する。ネイティブアプリケーションは、このAPIでDCPU-32向けに再ビルドされる。元のWindowsバイナリを実行するには、別個のx86、DOS、Win16環境が必要である。

ネイティブキューは、削除後のコンパクション中に保留中の項目を保持する。OEMでは、この操作の組み合わせがすでに削除された項目を返し、保留中の項目を失う可能性があった。ソートモードはキーとは別に格納されるため、キー`0x4000`は他の`i32`値と同等にアクセスできる。
