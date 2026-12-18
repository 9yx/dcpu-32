[English](README.md) · [Русский](README.ru.md) · [简体中文](README.zh-Hans.md) · 日本語

<a id="исполняемая-спецификация-на-lean"></a>

<a id="executable-specification-in-lean"></a>

# Lean による実行可能仕様

パッケージは Lean 4.35.0 とその標準ライブラリを使用します。ビルドは定理をチェックし、テスト例を実行し、トレース出力プログラムをビルドします。プロジェクトのルート ディレクトリから:

```sh
cd verification
lake build
lake exe trace 5 1211367423 1215299585 75513856 1086865408 3355443200
```

`trace STEPS WORD...` インターフェースは、予算とイメージの 32 ビット ワードを 10 進数として受け入れます。イメージはアドレス 0 から 64 MiB の RAM にリトルエンディアンでロードされます。追加の引数 `N:rx:BYTE` と `N:tick:US` は、インデックス N (0 始まり) のステップ前の外部イベントを指定します。単一の境界では、引数の順序が保持されます。引数 `disk:SECTORS:rw` または `disk:SECTORS:ro` は、指定されたサイズのゼロ媒体を接続します。既定ではディスクはありません。停止したコア、致命的エラー、またはアクティブな要求なしの待機は、最後に完了したステップの後にトレースを終了します。

各ステップ後の行には 34 個の 10 進数が含まれます:

```text
PC K IE PHASE r0 … r15 TVEC EPC ESTATUS CAUSE BADADDR PTBR ASID USP IP KSP TAG PA BYTES VALUE
```

K はカーネル モードでは 1 です。PHASE は値 0 (実行中)、1 (待機中)、2 (停止)、3 (致命的) を取ります。TAG は RAM への書き込みで 1、MMIO 読み取りで 2、MMIO 書き込みで 3 です。効果がない場合、最後の 4 つのフィールドはすべてゼロです。書き込みでは、トランザクション幅内で実際に転送された値が出力されます。失敗したトランザクションは効果を生みません。リポジトリのルートから `python3 scripts/conformance.py --build` を実行して Rust と Lean をビルドし、キャッシュありとなしのトレースを比較します。`--build` なしでは、スクリプトは既にビルドされたバイナリを使用します。`--case NAME` パラメータは別のシナリオを選択します (例: `--case uart-overflow-fifo-and-ack`)。複数のシナリオの場合は、パラメータを繰り返します。

<a id="проверенные-свойства"></a>

<a id="verified-properties"></a>

## 検証済みの性質

| 定義または定理 | 正確にチェックされる内容 |
| --- | --- |
| [Isa.lean](Dcpu/Isa.lean)、`signed_sx` | 1 から 32 ビットまでの幅の任意のフィールドについて、符号拡張はその整数値を保持します。トレースは、符号付きバイトおよびハーフワードのロード、極端な即値オペランド、および最小の I18 と J26 オフセットを持つ分岐をチェックします。|
| [Carry.lean](Dcpu/Carry.lean)、`add_pair`、`sub_pair` | 任意の 2 組のワードについて、ADD または SUB と符号なし比較 SLTU のシーケンスは、2⁶⁴ を法とする正確な和または差を与えます。定理 `add_carry` と `sub_borrow` は、下位ワードのキャリーとボローの寄与を定義します。|
| [Shift.lean](Dcpu/Shift.lean)、`shl_product`、`shr_quotient`、`asr_signed_quotient`、`asr_sign_extend` | 任意の 2 つの 32 ビット ワードについて、シフト量は 2 番目のオペランドを 32 で割った余りに等しくなります。SHL は 2³² を法とする 2 のべき乗を掛け、SHR は符号なし値を除算し、ASR は符号付き値を切り捨てで除算し、上位ビットを符号で埋めます。|
| [Divide.lean](Dcpu/Divide.lean)、`divu_remu_dividend`、`divs_rems_dividend` | 商と余りは式 `y·q+r` によって被除数を再構成します。符号なしの組では正確に、符号付きの組では 2³² を法として。ゼロ除算に対する 4 つの命令すべての結果と、−2³¹ / (−1) に対する符号付きの組の結果は別々に検証されます。|
| [Multiply.lean](Dcpu/Multiply.lean)、`mulhu_mul_product`、`mulhs_mul_product` | 任意の 2 つの 32 ビット オペランドについて、ワード対 `MULHU:MUL` は正確な符号なし積を与え、`MULHS:MUL` は符号付き積の 64 ビット 2 の補数表現を与えます。|
| [Multiply.lean](Dcpu/Multiply.lean)、`unsigned_mul_fits`、`signed_mul_fits` | 符号なし積がワードに収まるのは、MULHU がゼロの場合に限り正確です。符号付き積が −2³¹ から 2³¹−1 の範囲に収まるのは、MULHS が下位ワードを 31 ビットだけ ASR した結果に等しい場合に限り正確です。|
| [Memset.lean](Dcpu/Memset.lean)、`memset_word_writes_four_bytes`、`runtimeMemset_byte`、`runtimeMemset_word_address` | `ANDI` と `MUL` は下位バイトをワードの 4 つの位置すべてに複製します。プレフィックス、32 バイト ブロック、およびテールのモデルは、指定された RAM 範囲を正確に埋めます。各ワイド書き込みは整列され、32 ビット アドレスで表現可能であり、バッファ全体がアドレス空間に収まる場合は単一ページに収まります。|
| [Isa.lean](Dcpu/Isa.lean)、`decode_encode` と `encode_decode` | デコーダが受け入れる 32 ビット ワードと、有効なコードと予約ビットを持つ命令との間の相互逆変換。`fieldsR`、`fieldsI`、および `fieldsU` は、パックされた値 | からのフィールドの抽出を別々に検証します。
| [NativeRelocations.lean](Dcpu/NativeRelocations.lean) | 任意の 32 ビット ワードについて、任意のマスク下での新しいビットの書き込み、マスク外のビットの保持、および元の ORI のビット 17:10 がゼロの場合の LUI/ORI 対によるアドレス S + A の再構成が証明されます。PC18 または PC26 の符号付き範囲内の任意の整列された δ について、リロケーション フィールドを書き込んだ後、関数 `relativeTarget` が PC + 4 + δ を生成することが証明されます。逆方向は、任意の PC と任意のフィールド値について証明されます。デコードされたターゲットと PC + 4 の差は 2³² を法として 4 の倍数であり、対応する符号付き範囲にあります。モジュールの 7 つの公開定理はすべて Lean カーネルによってチェックされます。PC18 と PC26 では、両方向で 2³² を法とする算術が使用されます。同じ関数は、モデルで実行されたときに、成立した条件分岐、JMP、および JAL のアドレスを計算します。C++ と Rust の実装は、バックエンドのエンドツーエンド テストによってチェックされます。|
| [JumpTable.lean](Dcpu/JumpTable.lean)、`jump_table_guard`、`jump_table_index_truncation`、`jump_table_word`、`step_jump_from_register` | 元のビット幅での差の符号なし比較は、順序付けられた符号付き区間のキーを正確に受け入れます。整列されたテーブルが 32 ビット アドレス空間に収まる場合、受け入れられた 64 ビット インデックスは切り捨ての下で保持され、テーブル内の整列されたワード全体をアドレス指定します。`JALR ZERO,r,0` が読み取られ、保留中の IRQ がない場合、整列されたターゲットが PC になり、ジャンプ自体でミスアラインメント エラーが記録されます。どちらの場合も L は保持されます。|
| [Proofs.lean](Dcpu/Proofs.lean)、`step_zero`、`zero_discards` | 各成功したステップの後、ZERO はゼロとして読み取られます。レジスタ ポートを介して ZERO に値を書き込むと、状態が保持されます |
| `user_access_witness`、`user_ram_read` | U での成功したアクセスは、整列、テーブル ウォーキング、および PTE と物理ターゲットの許可チェックを通過しています。得られた結果は実行されたトランザクションに対応します。RAM 読み取りの場合、正確な物理アドレスと読み取られたバイトが示されます |
| [MmuProofs.lean](Dcpu/MmuProofs.lean)、`user_pte_matrix`、`walk_indices_in_page`、`table_word_in_ram`、`rejected_user_pte`、`user_executable_outside_ram` | 任意のフレーム番号に対して、許可テーブル U はフェッチ、ロード、ストア、CAS の有効な PTE を指定する。両方のウォークインデックスはテーブル内に収まり、ワードの読み出しには整列された完全な RAM ページが必要である。整列チェック後の許可拒否は PageFault を生じ、RAM 外の有効な実行可能ページを介したアクセスはトランザクション前に AccessFault を生じる。Rust テストは各アクセス種別について PTE の下位ビットの全 4096 通りの組み合わせを列挙し、以前の TLB 内容を用いた繰り返しを検査する。|
| `user_frame_isolation` | U におけるストアまたは CAS では、発行された物理フレームの集合外のすべてのバイトがその値を保持する。前提条件は通常のアクセス幅と、プロセスのフレーム集合に対する PTE 許可の正しい対応である。特に、カーネル、別プロセス、ページテーブルのメモリは、それらのフレームが書き込み用に発行されていなければ保護される |
| [Cas.lean](Dcpu/Cas.lean)、`step_cas_ram`、`read_written_word`、`cas_non_ram_fault` | 成功したフェッチ、許可された RAM アクセス、保留中 IRQ の不在の下で、1 回の CAS ステップはレジスタポートを介して古いワードを返す。アドレス、期待値、新値は、オペランドが一致する場合も含め、宛先レジスタが更新される前に取得される。比較が一致した場合、読み戻すとリトルエンディアンで新しいワードが得られる。一致しない場合、RAM は保存される。RAM 外では、CAS はデバイスとのトランザクション前に AccessWrite を返す。トレースはオペランドの一致、ZERO、および失敗した CAS 後の UART バイトの保存を検査する。|
| `file_end_marker_faults` | ファイル末尾を越えたページマーカーが任意の 3 つの保護ビットと任意のフレームフィールド番号を持つ場合、任意の整列された U アクセスに対してトランザクション前に PageFault を生じる。POSIX シグナルの選択とファイルの解放はゲストテストによって検査される。|
| `kernel_translation`、`kernel_mmio_private` | K は物理アドレスを直接使用する。ユーザー変換はボードおよびタイマーページ上でのデバイストランザクションを許可しない |
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`timer_uart_input_commute`、`input_batch_timer_uart_commute` | ボードモデルでは、単一パケット内で隣接する TICK と RX を入れ替えても、FIFO オーバーフロー時も含め、状態が保存される。シナリオ `timer-before-uart-at-boundary` と `uart-before-timer-at-boundary` は、タイマーが発火し 2 バイトが同時に受信された場合に、両方の順序を Rust と比較する。|
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`timer_ticks_coalesce` | ボードモデルでは、間に CPU ステップがない 2 つの隣接するティックは、間隔の合計が 64 ビットに収まる場合、それらの合計を持つ 1 つのティックと等価である。NOW カウンタ自体はオーバーフローし得る。シナリオ `timer-wrap` と `timer-wrap-coalesced` は、NOW オーバーフローとタイマー発火の境界で、両方の時間供給を Rust と比較する。|
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`irq_pending_by_source`、`irq_write_mask`、`irq_ack_selected` | タイマー、UART、PIO ディスクについて、各 IP ビットは自身のソースと自身のマスクビットによって決定される。マスクの書き込みはデバイス状態を保存する。IRQ_ACK は、マスクされたソースからの要求も含め、選択されたフラグのみを変更する。シナリオ `irq-ack-with-three-pending-sources` は、3 つの同時要求の配送と確認応答を Rust と比較する。|
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`timer_tick_before_deadline`、`timer_tick_at_deadline`、`timer_tick_keeps_pending`、`timer_acknowledge_and_cancel`、`timer_snapshot_survives_tick` | 期限前のティックは残りカウントを減少させ、IRQ 要求を保存する。境界時および境界後では、アクティブなタイマーが要求を上げ、残りカウントをゼロにする。後続のティックは要求を保存する。確認応答はカウントを保存し、キャンセルはそれを停止する。上位ワードの読み出しは、下位ワードが読み出されたときに取得されたスナップショットを返す。シナリオ `timer-snapshot-across-low-word-wrap` は、2³² 境界をまたぐ両方の半分の読み出しを Rust と比較する。|
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`uart_receive`、`uart_receive_bounded`、`uart_read_data`、`uart_acknowledge` | 空きがあれば、入力バイトは FIFO の末尾に追加される。オーバーフロー時には、キューは完全に保存され、オーバーラン・フラグが設定される。読み出しは最古のバイトを除去し、空のキューは `0xffffffff` を返す。IRQ コントローラまたは UART レジスタを介した UART の確認応答は、オーバーランをクリアし、キューを保存する。シナリオ `uart-overflow-fifo-and-ack` は、全 256 回の読み出し、確認応答後の IRQ レベル、および空キュー表示を Rust と比較する。|
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`pio_read_sector`、`pio_write_sector`、`pio_read_only_write` | 読み出しは選択されたセクタの 128 ワードをアパーチャにコピーし、媒体を保存する。成功した書き込みは 128 個のアパーチャワードを選択されたセクタに転送し、他のすべてのアドレスを保存する。利用可能な読み取り専用媒体への書き込みはコード 3 を返し、コマンド完了状態のみを変更する。トレース比較は、両方の Rust キャッシュモードで、セクタ境界、隣接セクタ、および書き込み拒否のワードを検査する。|
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`pio_rejects_command_while_done`、`pio_missing_media`、`pio_out_of_range`、`pio_flush`、`pio_acknowledge` | 新しいコマンドは、前のコマンドが確認応答される前に拒否される。媒体の不在は LBA チェックより優先され、READ または WRITE での範囲外アクセスは書き込み保護および I/O エラーより優先される。FLUSH はアダプタ結果に依存し、可視ディスクワードとバッファを保存する。DISK_ACK または IRQ_ACK を介した確認応答は DONE をクリアし、RESULT を保存する。`disk-range-ack-and-flush` トレースは、媒体外の LBA での READ と FLUSH、確認応答後の RESULT の読み出し、および IRQ 状態を検査する。|
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`pio_lba_low_write`、`pio_lba_high_write` | LBA のいずれかの半分を書き込むと、後続のレジスタ読み出しではその半分のみが変更される。シナリオ `disk-sparse-high-lba` は、スパースイメージ内のセクタ 1 と 2³² + 1 の書き込み、FLUSH、読み出しを Rust と比較する。テスト `file_disk_validates_persists_and_reopens` は別途、ゲストの FLUSH 直後にファイルを読み出し、再オープン後に両方のセクタを検査する。|
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`pio_backing_failure`、`pio_backing_failure_irq` | READ、WRITE、または FLUSH がストレージに到達してエラーを受信した場合、モデルでは DONE と RESULT のみが変更される。ディスク要求は、ソースが有効でマスクが許可する場合に可視となる。DISK_ACK を介した確認応答は要求をクリアし、コード 4 は依然として RESULT から読み出される。Rust テスト `adapter_failure_preserves_window_and_exposes_result_four` は 3 つのコマンドすべてに対してアダプタ拒否を供給し、RESULT とデータウィンドウの保存を検査する。|
| [BoardProofs.lean](Dcpu/BoardProofs.lean)、`step_pio_busy_store` | 命令フェッチが成功し、保留中 IRQ がない場合、DONE が設定された状態で K から DISK_CMD への STW 書き込みは AccessWrite を生じ、プロセッサを元の PC で停止させる。ボード状態と RAM は保存され、バス効果はない。シナリオ `disk-busy-command-fault` は、まず成功したコマンド、次に書き込み拒否を Rust と比較する。|
| `user_fault_precise` | 保留中 IRQ がない状態での U における実行可能命令エラーは、GPR、USP、KSP、RAM、ASID、PTBR、およびボード全体を保存する。トラップコンテキストは元の PC、原因、およびアドレスを含み、制御は IE=0 で TVEC の K に移る |
| `sys_eret` | 保存されたコンテキストと整列された継続アドレスを持つ実行済みの SYS と ERET は、U を復元し、IE を設定し、PC+4 から継続し、ユーザーデータを保存する。コマンド間のハンドラの実行はこのコンテキストを保存しなければならない |
| `wfi_boundary`、`waiting_without_pending`、`waiting_resume_masked` | `WFI` は PC+4 で命令を完了する。スリープ中のプロセッサは非ゼロの IP を待つ。IP≠0 かつ IE=0 の場合、継続アドレスから通常のステップを実行する。|
| `irq_preempts_fetch`、`irq_eret`、`kernel_fault_stops` | 有効な IRQ はフェッチをバイパスし、PC、モード、レジスタ、およびボードを保存する。エントリは KSP を選択し、IE をクリアする。保存されたコンテキストと整列された EPC を持つ ERET は、PC、モード、およびスタックポインタを復元する。保留中 IRQ がない状態での K における同期エラーは、プロセッサを元の PC で Fatal にする。トレース比較は、無効なワードの前の IRQ エントリと、ソースがマスクされた同じワードでの致命的エラーを検査する。|
| `replay`、`replay_resume` | 遷移は決定的である。任意のイベントパケット列に対して、中間状態を保存して実行を再開すると、連続実行と同じ最終状態が得られる |
| [SharedFrames.lean](Dcpu/SharedFrames.lean) | マッピングの設定、継承、解放、および置換は、フレームの占有ビット、参照カウント、およびマッピングリストの一貫性を保存する。最後の参照を解放するとフレームは空きになる。`MAP_FIXED` が異なる所有者を持ち、フレームが空きである場合、古いデータは所有者からアクセス可能なままであり、新しいマッピングはゼロを受け取る。フレームが利用できない場合、モデルは拒否を返す。|

[Dcpu/Examples.lean](Dcpu/Examples.lean) は、[制御仕様](../docs/conformance.ja.md) から公開された 3 つの小さなイメージと 8 つの保護シナリオを実行する。これには書き込み拒否と再試行、ASID 再利用、CAS、特権、エラー順序、ハードウェア IRQ、WFI、および致命的なハンドラエラーが含まれる。これらは具体的な初期状態を持つ、個別に検査可能な例である。

`user-jump-table-*` の 9 つのシナリオは Lean と Rust のトレースを比較する。それらは範囲チェック、読み取り専用ページからのロード、および U における間接ジャンプを実行する。シナリオにはテーブルミス、キー境界値、およびターゲットエラーが含まれる。拒否されたキーについてはテーブルページが存在しないため、それへのいかなるアクセスも結果を変えるであろう。定理は算術とマシンステップをカバーする。LLVM テーブル生成とそのアドレスのリンクは、別のマシンテストによって検査される。[トレース比較](../scripts/conformance.py) · [LLVM マシンテスト](../tools/llvm-dcpu32/tests/machine/check.py)

`fencei-alias-new-code` を検査するとき、カーネルはすでにフェッチされたマシンワードを置き換え、FENCEI を実行し、同じページの異なる仮想アドレスで U に戻る。プログラムは新しいワードを実行する。`fencei-alias-illegal` では新しいワードが再フェッチアドレスで Illegal を生じる。両方のトレースは、キャッシュ有効時と無効時で Rust と比較される。

<a id="границы-модели"></a>

<a id="model-boundaries"></a>

## モデル境界

`memset` モデルは RAM への書き込みをフェーズごとに指定する。定理はメモリ内容とアドレス算術をカバーする。ページの可用性はアクティブな MMU チェックによって別途決定される。ジャンプやポインタ返却を含むアセンブリ命令の実行は、[ランタイムエンドツーエンドテスト](../tools/llvm-dcpu32/tests/check.sh) によって検査される。

`memcmp` モデルは、16 バイト未満のバッファおよび下位 2 ビットが異なるアドレスに対するバイト単位パスの選択をカバーする。他のバッファについては、整列までバイトを比較し、次にワード、次にバイト単位の残りを比較する。定理 `memcmp_buffer_first_mismatch` は、最初の差異のオフセットが任意の長さに対してバイト単位探索と一致することを証明する。等しいバッファの場合、結果は `none` である。定理 `memcmp_word_access` は、各ワード読み出しペアの整列、および 4 バイトすべてが指定された長さ内に収まることを確立する。RAM モデルのアドレスは自然数で表され、16 バイトの 1 ブロックは 4 つのワード比較で表される。[Memcmp.lean](Dcpu/Memcmp.lean)

[Tlb.lean](Dcpu/Tlb.lean) は、ASID と仮想ページでタグ付けされた 256 スロットを持つ別個の TLB モデルを記述する。異なるタグとの衝突がミスを生じること、`TLBI` が現在の ASID をフラッシュし他の ASID のルックアップ結果を保存することが証明される。`translate_after_tlbi` は、フラッシュ後の任意のアクセスに対して変換が現在のテーブルのウォークと一致することを証明する。シナリオ `asid-collision-and-revoke` は、同じインデックスを持つ ASID への切り替え、ASID 再利用、および権利の取り消しを含む Lean と Rust のトレースを比較する。

[DecodeCache.lean](Dcpu/DecodeCache.lean) は、物理ワード番号によって 256 個のデコードキャッシュスロットをモデル化する。エントリはマシンワード、デコードされた命令、およびそれらが対応するという証明を格納する。`probe_matches` は、キャッシュ結果が直前に読み出されたワードのデコードと一致することを証明する。`step_matches` は、IRQ、待機、および例外を含む、そのようなキャッシュの任意の内容に対して 1 ステップ分のアーキテクチャ状態の等価性を確立する。`fetch_fault_keeps_cache` はフェッチチェックが失敗したときにキャッシュを保存し、`fencei_clears` は FENCEI が実行されたときの完全なフラッシュを証明する。

[Machine.lean](Dcpu/Machine.lean) はすべての命令、IRQ エントリ、正確な例外転送、および待機モードを記述する。[Memory.lean](Dcpu/Memory.lean) はすべてのユーザーアクセスで完全な 2 レベルページテーブルウォークを実行する。ベーストレースモデルは常に現在の RAM 内容を見て、現在のページテーブルを使用する。デコードキャッシュ証明は同じウォークを使用する。キャッシュされたマシンと比較するには、プログラムは規定の FENCEI と TLBI を実行しなければならない。分離仮説は、マイクロカーネルが許可を正しく設定し、保護されたテーブルやフレームへのアクセスを許可しないことを要求する。明示的に共有されたページは、付与された権利に従ってアクセス可能なままである。

共有フレームモデルは、マッピングリストを占有ビットおよびカウンタとは別に格納する。定理は、削除されるマッピングが存在すること、子マッピングがまだ存在しないこと、および継承中にカウンタが 1 バイトに収まることを仮定する。モデルはフレーム内容を任意の数で表し、新しいフレームの可用性に関する呼び出し元のチェックの結果を受け入れる。複数フレームの容量チェックとページテーブルとの統合は、[マイクロカーネルテスト](../os/kernel/src/dcpu32/memory/anonymous.rs) と [ゲストシナリオ](../os/user/src/bin/vm-probe.rs) によって検査される。

[Board.lean](Dcpu/Board.lean) はタイマー、UART、IRQ コントローラ、および PIO ディスクの決定的モデルを指定する。ゲストはアトミックなセクタ更新を見る。デバイスは DMA を実行しない。端末効果は送信順に格納され、外部ディスク拒否はモデル状態によって設定できる。ホストファイルシステム、実時間、OS アダプタ、および外部カーネルの正しさの性質は証明の範囲外である。トレースは実行されたプログラムについて Rust と Lean を比較する。ここでの普遍定理は Lean 定義を参照する。
