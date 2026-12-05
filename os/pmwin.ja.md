[English](pmwin.md) · [Русский](pmwin.ru.md) · [简体中文](pmwin.zh-Hans.md) · 日本語

<a id="presentation-manager-в-dcpu-32"></a>

<a id="presentation-manager-in-dcpu-32"></a>

# DCPU-32 におけるプレゼンテーションマネージャ

ネイティブ Rust モジュール PMWIN は、OS/2 1.10 (4.99) の名前と序数を使用します。`Disk04.img` の元の PMWIN.DLL は SHA-256 `26bd7c68fe20bf6036473215fbb80ec4615b934be784be7848667f1612edc977` を持ちます。[リスト](pmwin-exports.tsv) は、常駐テーブルと非常駐テーブルからの 321 個の名前付きエクスポートを列挙します。`native_entry` のダッシュは、まだ実装されていないエントリポイントを示します。関数の契約は [Microsoft OS/2 Programmer’s Reference, Volume 2](../docs/os_2/Microsoft_-_OS2_Programmers_Reference_Volume_2_Version_1.1_1989.pdf) に記述されています。

[ネイティブ DLL](win-user/examples/pmwin.rs) は HAB と HMQ を管理し、メッセージを送信およびフィルタし、時刻とポインタ位置を返します。アプリケーションはスレッドコンテキストと QMSG バッファを渡します。グラフィックスサーバは `/dev/pmqueue` を介して HMQ を発行します。キューはスレッドと開いているファイル記述子にバインドされ、送信者は HMQ によってそれをアドレス指定します。サーバは送信時に時刻とポインタ位置を記録します。サイズゼロは 10 エントリを選択します。PM_REMOVE を用いた読み取りは、残りの順序を保ちながら選択されたエントリを削除します。WinGetMsg は適切なメッセージを待ち、WM_QUIT を受信した後に FALSE を返します。WinWaitMsg は最後のキュー走査以降の適切な新規メッセージを待ち、読み取り用のメッセージを保持します。ビルド 4.99 の動作によれば、WinTerminate は成功を返し、WinDestroyMsgQueue までキューをアクセス可能なままにします。

グラフィックスサービスは `/dev/pmqueue` を介してオブジェクトウィンドウ用の HWND を割り当て、それらを HMQ に関連付けます。アプリケーションは WinRegisterClass を介してプライベートクラスを登録し、WinQueryClassInfo を介してその記述を読み取ります。WinCreateWindow は登録されたクラスからオブジェクトウィンドウを作成し、WM_CREATE と WM_ADJUSTWINDOWPOS を伴ってそのウィンドウプロシージャを呼び出します。WinQueryWindowPos は結果のジオメトリを返します。WinDispatchMsg は QMSG からのメッセージをウィンドウプロシージャに渡し、その結果を返します。WinDestroyWindow は WM_DESTROY を介して親と子に通知します。サービスはサブツリーの HWND を取り消し、それに宛てられたメッセージを削除します。

WinPostMsg はメッセージをウィンドウのキューに送り、HWND がゼロの場合は現在のスレッドのキューを使用します。WinGetMsg と WinPeekMsg は、指定されたウィンドウとその子ウィンドウのメッセージを選択します。WinCreateWindow は、追加のクラスデータを持たないプライベートクラス、オブジェクトウィンドウ、デスクトップウィンドウ、同じスレッド内の子ウィンドウをサポートします。

WinSetWindowPos と WinShowWindow は、ジオメトリ、順序、可視性をグラフィックスサービスのレジストリに保存します。WinIsWindowVisible は祖先の可視性を考慮します。無効な領域を持つ可視ウィンドウは、ポストされたメッセージとタイマーの後に WM_PAINT を受け取ります。WinInvalidateRect は領域をウィンドウ境界にクリップし、WinQueryUpdateRect はその境界矩形を返します。子ウィンドウフラグを指定すると、WinInvalidateRect は領域を各可視子孫の座標に変換します。WinValidateRect はウィンドウ領域全体の検証と、同じフラグを指定したサブツリー全体の検証をサポートします。

WinSetMultWindowPos は、同じ親を持つウィンドウをグラフィックスサービスの一回の操作で更新する。大きな配列は 9P で分割転送する。ウィンドウプロシージャは、サービスが一括更新を適用する前に位置を調整でき、すべての更新が反映された後に通知を受け取る。

WinIsWindow は HWND の有効性をチェックし、WinIsChild はウィンドウ自体を含むサブツリーへの所属をチェックします。WinMapWindowPoints はサーバツリーからオフセットを取得し、OS/2 4.99 の符号付き下位ワードに関する規則に従って座標を変換します。WinWindowFromPoint は可視性とウィンドウ順序を考慮し、直接の子の中またはすべての子孫の中を検索し、見つかった HWND をロックできます。これらのクエリは HMQ が作成される前でも機能します。CS_HITTEST の特別な処理はまだ未解決です。

WinLockWindow は HWND ごとにプロセス単位のロックカウントを維持する。WinQueryWindowLockCount は合計カウントを返す。同じプロセスの別スレッドがロックを解放でき、プロセス終了はそのロックを解放する。WinDestroyWindow は WM_DESTROY を送信し、その後 POSIX poll を介してグラフィックスサービスがサブツリーを削除できるまで待機する。待機中、そのサブツリーへの新規ロックは拒否される。

WinQueryWindow は親、最上位と最下位の直接の子、および現在の Z オーダーにおける隣接ウィンドウを検索する。グラフィックスサービスは同じ要求内で見つかった HWND をロックできる。WinCreateWindow は同じキューからのオーナーを受け入れる。WinSetOwner はこの関連付けを変更または解除する。QW_OWNER は保存された HWND を返し、オーナーが既に破棄されている場合も含む。QW_FRAMEOWNER はオーナーの生存する祖先の中から同じ親を持つウィンドウを検索する。ALT+ESC のためのメインウィンドウの走査はまだ未解決である。

WinQueryClassName は終端 NUL を付けてクラス名をバッファにコピーする。長さがゼロの場合、呼び出し元は完全な名前のための領域を提供する。WinQueryWindowProcess はウィンドウのキューから作成者の PID と TID を取得する。デスクトップとオブジェクトウィンドウについては、グラフィックスサービスの PID とそのメインスレッドの TID が返される。

WinIsWindowEnabled はウィンドウ自身の WS_DISABLED ビットを読み取る。WinEnableWindow はこのビットを変更し、変更されたアプリケーションウィンドウに同期的に WM_ENABLE を送信する。同じセッションの別プロセスにある場合も含む。デスクトップとオブジェクトウィンドウも状態の変更を許可する。グラフィックスサービスはプロセス内の子ウィンドウについて自身のビットを保持する。同じ値での繰り返し呼び出しは状態とメッセージキューを変更しない。

WinEnableWindowUpdate は WM_SHOW なしでウィンドウとそのサブツリーの可視性を変更する。アプリケーションウィンドウの可視性を復元するとき、グラフィックスサービスはそのクライアント領域全体を無効化する。デスクトップが非表示の間、そのサーフェスは出力に参加しない。

WinSetFocus はデスクトップ内のフォーカスを変更し、同期的に WM_SETFOCUS を送信する。フォーカス喪失通知では WinQueryFocus はまだ以前の HWND を返し、フォーカス獲得通知では既に新しいものを返す。ウィンドウの破棄は WM_DESTROY の前にフォーカスを解除する。要求に応じて、WinQueryFocus は返された HWND をロックする。ウィンドウのアクティブ化とフォーカスを介したハードウェア入力の配信はまだ未解決である。

WinSetPointerPos と WinQueryPointerPos はグラフィックスサービスのポインタ位置を使用する。座標は画面の左下隅から測定される。WinSetPointerPos はそれらを画面の端にクランプし、現在のポインタ拘束領域を考慮する。

WinWindowFromID は直接の子の中を検索し、ID が一致する場合、現在の Z オーダーで最上位のウィンドウを返す。WinBeginEnumWindows は子の元の順序を保持する。HWND がゼロの場合はデスクトップウィンドウを選択する。WinGetNextWindow は破棄された HWND をスキップし、WinLockWindow が FALSE で呼び出されるまで返された各ウィンドウをロックする。ゼロの結果の後、次の呼び出しは同じスナップショットの走査を再開する。グラフィックスサービスはセッションごとに最大 16 個のスナップショットを保存する。WinEndEnumWindows はスナップショットを解放する。プロセス終了はそのスナップショットとロックを解放する。

WinMultWindowFromIDs は各 ID について最下位のウィンドウを返し、重複を含む一致する直接の子をすべてカウントする。WinRegisterClass は各ウィンドウのデータのサイズを指定できるようにする。グラフィックスサービスは HWND が破棄されるまでそれを保存し、USHORT、ULONG および WinSetWindowBits マスクのバイトオフセット境界をチェックする。QWS_ID は検索ツリー内の ID を変更する。QWL_STYLE はウィンドウの可視性に結び付けられている。QWL_HMQ は読み取り可能である。QWL_HMQ を介したキューの再割り当てはまだ未解決である。

子ウィンドウの移動、縮小、非表示または破棄は、親の露出部分を無効化する。サイズ変更なしの移動では、子ウィンドウの以前にクリップされた部分も、可視領域内にある場合は無効になる。SWP_NOREDRAW は位置と可視性の変更による無効化を抑制する。

WinFillRect は論理テーブルからの色で半開矩形を塗りつぶす。WinInvertRect はピクセルビットを反転する。両関数はデバイス座標で動作し、HPS クリッピングを尊重し、その属性を保持する。

WinBeginPaint はデスクトップウィンドウまたはその子孫のクライアント領域にサイズを合わせた借用 GPI プレゼンテーション空間を持つ [Paint](win-user/src/pmwin/paint.rs) を受け入れる。メモリコンテキストの場合、アプリケーションはまず [guest example](programs/src/bin/pmwin-probe.rs) のようにビットマップを選択する。`/dev/pmqueue` を介して、WinBeginPaint は更新領域を取得し、描画をその領域に制限する。WinEndPaint は GPI 状態を復元し、変更された領域を MONO1 形式で 9P と Sysmem を介して転送する。呼び出し間の新しい無効化は次の WM_PAINT のために保持される。転送が失敗した場合、DLL はその領域を再び無効化する。

グラフィックスサービスは HWND オーナーの PID と領域の境界をチェックし、サーフェスサイズが変わらない場合は隣接ピクセルを保持し、Hercules 上でウィンドウを出力する。子ウィンドウのサーフェスは祖先のジオメトリと可視性に従い、それらのクライアント領域にクリップされ、そのブランチの順序で出力される。ウィンドウまたはキューを閉じるとサーフェスが削除される。バッファは 4 つの共有コンポジタスロットを使用し、各スロットは最大 720 × 348 ピクセルである。GPI プレゼンテーション空間の自動作成はまだ未解決である。

WinSendMsg は同じスレッド内のウィンドウに対してウィンドウプロシージャを直接呼び出す。リモート HWND の場合、同期呼び出しは `/dev/pmsend` を経由し、ウィンドウプロシージャの結果を返す。送信者が待機している間、それは HMQ を介して着信する同期呼び出しを処理する。そのような呼び出しはポストされたメッセージフィルタをバイパスし、ポストされたメッセージをキューに保持する。アドレス空間間では、プロトコルは 2 つの 32 ビット MPARAM を値として転送する。

WinQueryQueueStatus は現在のキューの新規および保留中のポストされたメッセージ、同期呼び出し、タイマーおよび再描画のマスクを返す。クエリはメッセージを削除せず、WinWaitMsg 状態を変更しない。ハードウェア入力インジケータは、それが PM キューに配信されると表示される。

WinInSendMsg は、ウィンドウプロシージャが別スレッドからの同期配信の内部で実行されているかどうかを判定する。フラグはネストされた呼び出し間で保持され、ウィンドウプロシージャが戻った後に復元される。HAB 値は結果に影響しない。

WinQueryVersion は PMWIN OS/2 4.99 で観測された値 0x00000A0A を返します。この呼び出しは PM の初期化やキューの作成を必要としません。

WinQuerySysValue はグラフィックスサービスを介してデスクトップシステムパラメータを読み取る。サイズはデバイスから取得され、ダブルクリック時間、ボタンスワップおよびカーソル点滅速度は Win32 セッション設定と一致する。WinSetSysValue は書き込み可能なパラメータのみを変更する。WinAlarm はこれらの設定から選択された信号の継続時間と周波数を使用し、既存のスピーカーポートを介して信号を送信する。

WinQuerySysColor はシステム RGB カラーを読み取る。WinSetSysColors は連続 RGB テーブルまたはインデックスと RGB のペアを受け入れる。グラフィックスサービスはテーブルを全体として適用し、デスクトップの子ウィンドウに WM_SYSCOLORCHANGE を配信し、配信後に再描画をスケジュールする。WinBeginPaint は GPI の現在のパレットを取得し、WinFillRect はシステムインデックスにそれを使用する。検証済みの OS/2 4.99 ビルドと同様に、LCOL_RESET と空のテーブルでの呼び出しは現在の色を保持する。

WinSetSysModalWindow は共有グラフィカルセッションにシステムモーダルウィンドウを設定する。モーダル中の物理キーとマウスボタンは、モーダルウィンドウまたはその子孫の PM キューに送られる。他のウィンドウのキューはアプリケーションメッセージを受信し続ける。WinQuerySysModalWindow は現在のウィンドウを返し、要求に応じて WinLockWindow が呼び出されるまでそれを保持する。

WinSetCapture はポインタを PM ウィンドウまたはスレッドキューに固定する。WinQueryCapture はキャプチャしているウィンドウを返し、要求に応じて WinLockWindow が呼び出されるまでそれを保持する。キャプチャが解放されると、グラフィックスサービスは現在のポインタ位置から WM_MOUSEMOVE の受信者を再決定する。

WinGetPhysKeyState はグラフィックスサービスを介してスキャンコードでハードウェア状態を読み取る。上位ビットはキーが押されているかどうかを示し、下位ビットは新規押下を報告し、読み取り時にクリアされる。

WinGetKeyState はキュー内のテーブルから仮想キーを読み取る。WinSetKeyboardStateTable は 256 バイトのテーブル全体をアプリケーションとサービスの間でコピーする。ハードウェアメッセージを受信すると論理キーとボタンが更新される。ハードウェア状態は WinGetPhysKeyState を介して独立して利用可能である。

WinRegisterWindowDestroy はウィンドウの登録カウンタを変更する。カウンタが正の間、WinDestroyWindow は WM_DESTROY の前にデスクトップウィンドウに同期的に WM_OTHERWINDOWDESTROYED を配信する。メッセージは破棄されるウィンドウの HWND を運ぶ。

WinBroadcastMsg は選択されたウィンドウに同期または遅延メッセージを送信する。グラフィックスサービスは配信前に受信者リストを固定し、BMSG_POSTQUEUE モードは各アクティブキューに null HWND を持つメッセージをポストする。

WinQueryWindowTextLength は WPM_CCHTEXT フラグを付けて WM_QUERYWINDOWPARAMS を介してウィンドウプロシージャに長さを要求する。別のスレッドまたはプロセスから呼び出された場合、受信者は自身のメモリに WNDPARAMS を作成する。数値結果のみが 9P を介して返される。

WinSetWindowText は WPM_TEXT フラグを付けて WM_SETWINDOWPARAMS を呼び出す。プロセス間呼び出しは POSIX と 9P を介して文字列をチャンクで配信する。サービスは完全な転送後にのみ受信者を呼び出し、受信者のキューのみが呼び出し識別子によってバッファを読み取ることができる。

WinQueryWindowText は WPM_TEXT および WPM_CCHTEXT フラグを付けて WM_QUERYWINDOWPARAMS を呼び出す。リモート呼び出しでは、サービスは要求された容量内でテキストを収集し、ウィンドウプロシージャが応答した後に呼び出し元に返す。

WinSubclassWindow は単一の HWND のウィンドウプロシージャを置き換え、以前のものを返す。置き換えは同じプロセスの別スレッドのキューへの配信時にも適用される。クラスの登録は新しいウィンドウのために元のプロシージャを保持する。

WinSendDlgItemMsg は WinWindowFromID を介して ID で子ウィンドウを見つけ、WinSendMsg を介してそのウィンドウプロシージャを同期的に呼び出す。WinSetDlgItemText は同じウィンドウ検索を使用し、WinSetWindowText を介して文字列を渡す。WinQueryDlgItemText は見つかったウィンドウに対して WinQueryWindowText を呼び出す。WinQueryDlgItemShort は 10 進テキストを 16 ビット値に変換し、接尾辞が無効な場合は数値プレフィックスを保持する。WinSetDlgItemShort は符号付きまたは符号なしの 16 ビット値を 10 進 ASCII 文字列に変換する。

WinQueryWindowPtr と WinSetWindowPtr はウィンドウの予約メモリ内のポインタ値を読み書きする。インデックス QWP_PFNWP の場合、ウィンドウプロシージャのアドレスはプロセス自身のレジストリに保存される。

WinMapDlgPoints はダイアログ座標をピクセルに変換し、またその逆を行う。システムフォント 8×8 の PM モードでは、水平単位は文字セル幅の 4 分の 1 に等しく、垂直単位はその高さの 8 分の 1 に等しい。

WinEnumDlgItem はダイアログの直接の子を Z オーダーで列挙する。開始 HWND はネストされたウィンドウに属してもよい。グラフィックスサービスは検索操作中に必要に応じて選択された HWND をロックする。

WinQueryQueueInfo は PID、TID およびキュー容量を返す。HMQ_CURRENT は呼び出しスレッドのキューを表す。不完全な要求は構造体の要求された整数ワードのみをコピーする。

WinOpenClipbrd はスレッドの代わりにグラフィカルセッションの共有クリップボードを取得する。ビジーなクリップボードの待機は POSIX poll を経由し、着信する同期 PM メッセージを許可する。WinCloseClipbrd は取得を解放し、WinEnumClipbrdFmts はクリップボードの取得とは独立して共有ストレージから形式を列挙する。

WinQueryClipbrdFmtInfo は Win32 アプリケーションが使用するのと同じバッファを介して形式属性を報告する。クエリはバッファを取得せずに利用可能である。形式が存在しない場合、出力値は保持される。PM は対応する形式番号と、フラットアドレス空間内のテキストに対して CFI_POINTER を報告する。

WinSetClipbrdData はメモリ範囲からテキストおよび任意のデータを保存し、ビットマップとメタファイルを GPI オブジェクトとして受け入れる。オブジェクトの転送が成功した後、アプリケーションが CFI_OWNERFREE を指定していない限り、元のハンドルは解放される。ビットマップはパレット、物理寸法および画像行を転送する。WinQueryClipbrdData はオブジェクトを受信者のメモリに復元するか、必要なサイズを返す。標準 PM グラフィックス形式は独自の表現を使用する。テキストとユーザーデータは Win32 との共有バッファに保存される。

9P サービスは書き込みが完全に受信された後、データとフラグを同時に公開する。遅延形式はオーナーに WM_RENDERFMT をトリガーする。PMWIN は POSIX poll を介して待機している間にキューメッセージを処理する。

WinSetClipbrdOwner はクリップボードの取得とは独立してオーナーを割り当てる。WinQueryClipbrdOwner は返された HWND をロックしてもよい。WinEmptyClipbrd はオーナーに WM_DESTROYCLIPBOARD を配信し、データをクリアする。オーナーウィンドウが破棄されると、PMWIN はそれに WM_RENDERALLFMTS を送信し、所有権を解放する。

WinSetClipbrdViewer は単一の PM ビューアを割り当て、直ちにそれに WM_DRAWCLIPBOARD を配信する。WinQueryClipbrdViewer は HWND をロックしてもよい。WinCloseClipbrd はバッファ変更後に通知を配信する。ウィンドウが破棄されると、登録は削除される。Win32 アプリケーションは共有バッファのために独自のビューアチェーンを維持する。

WinCreateAtomTable と WinQuerySystemAtomTable は、POSIX および 9P を介してプライベートおよび共有のアトムテーブルをアプリケーションに公開する。名前は大文字と小文字を区別し、数値アトムはエントリを占有しない。WinAddAtom と WinDeleteAtom は参照カウントを変更する。プライベートテーブルはプロセスの終了時に解放される。セッションはシステムテーブルを含む 32 個のテーブルを予約し、256 個の名前を最大 255 バイト長まで保持する。サイズとバケット数のパラメータはシグネチャに保持される。

WinGetCurrentTime は、POSIX のモノトニッククロックを介してシステム起動からのミリ秒を返します。OS/2 4.99 と同様に、この呼び出しは渡された HAB やキューの存在に依存しません。

WinStartTimer はウィンドウタイマーを作成または更新します。HWND が null の場合、グラフィックスサービスはスレッドタイマー ID を割り当てます。WM_TIMER はキューフィルタを通過し、逃した間隔は単一の保留メッセージに合体されます。WinWaitMsg は新しい WM_TIMER で起床します。削除せずにピークした後、そのインスタンスはもはや WinWaitMsg を起床させません。WinStopTimer は保留中の通知とともにタイマーを削除します。ブロッキング読み取りの場合、DLL は 9P を介して最も近い適切な期限を取得し、残り時間を POSIX poll に渡します。

`make -C os pmwin-check` を実行すると DLL とゲストイメージがビルドされます。[ゲストプログラム](programs/src/bin/pmwin-probe.rs) は POSIX と 9P を介してアーカイブから `/native/PMWIN.DLL` をロードし、名前と序数でアドレスを照合し、別のプロセスからの送信を検証します。[グラフィックスサーバー](user/src/ninep/pm_queue.rs) はフィルタによる選択を実行し、POSIX poll を介して準備完了を報告します。単一のセッションは最大 24 個のキューを保持し、最大 256 個のエントリを予約します。マイクロカーネルは分離と IPC を提供します。

[RECTL 操作](win-user/src/pmwin/rect.rs) には、構築、コピー、比較、オフセット、インフレート、交差、結合、減算が含まれます。構造体は 4 つの LONG を格納します。元の 4.99 と同様に、WinCopyRect はすべてのビットをコピーし、幾何演算は下位の符号付きワードを使用します。左端と下端は矩形に含まれます。上端と右端は除外されます。WinMakeRect と WinMakePoints は座標をその場で符号付きワードに変換します。
