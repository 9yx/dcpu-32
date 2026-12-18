[English](README.md) · [Русский](README.ru.md) · [简体中文](README.zh-Hans.md) · 日本語

<a id="интерфейс-гостевого-процесса"></a>

<a id="guest-process-interface"></a>

# ゲストプロセスインターフェース

Rustアプリケーションは`dcpu32_user::write(fd, bytes)`と`dcpu32_user::getpid()`を呼び出す。短い書き込みはレジスタで最大8バイトを渡す。より大きな書き込みでは、コンソールと通常ファイルはIPCバッファを介して呼び出しごとに最大4096バイトを受け付ける。データの一部がすでに転送され、次の操作が失敗した場合、クライアントは転送されたバイト数を返す。操作番号とワード順は[IPCプロトコル](src/protocol.rs)に記載されている。

`getpid()`はマイクロカーネルから直接プロセスPIDを取得する。IPCで使用され、ミューテックスの所有者を検証するために使われるスケジュールされたタスクのIDは、別の呼び出し`CURRENT_TASK_ID`によって返される。クライアントは、古いカーネルのイメージ向けにPOSIXサーバーを介してパスを保存する。[プロセスABI](../abi/src/process.rs)

サーバーは、各ブートクライアントに対して32ディスクリプタの別個のテーブルを保持する。スロット0はUARTからの読み取り用に開かれており、スロット1と2は書き込み用の同じ開かれたコンソールを参照する。`dup`は最小の空き番号を返し、`dup2`は指定されたスロットを再割り当てし、`close`は1つの参照を解放する。同じ開かれたファイルの複製は位置を共有し、新しい`open`はそれぞれゼロから開始する。テーブルは[descriptors.rs](src/descriptors.rs)にある。

`posix_close(fd, 0)`は`close(fd)`と同じ規則でディスクリプタを解放する。両方の呼び出しは、シグナルハンドラに配信する前にクローズを完了するため、`POSIX_CLOSE_RESTART`は0と等しい。非ゼロのフラグでは、有効なディスクリプタがクローズされ、その後呼び出しは`EINVAL`を返す。[Cヘッダー](include/unistd.h) · [POSIX closeとposix_close](https://pubs.opengroup.org/onlinepubs/9799919799/functions/posix_close.html)

Cでは、呼び出し`close`と`posix_close`は、ディスクリプタクローズ要求を送信する前に保留中のキャンセルをチェックする。スレッドが終了すると、ライブラリはクリーンアップハンドラとスレッドデータデストラクタの前にキャンセルを無効にする。これらの関数は、キャンセル要求の後に終了が始まった場合でもディスクリプタをクローズする可能性がある。[ゲストチェック](tests/pthread-cancel-close.c)

短い読み取りでは、端末はレジスタで最大8バイトを渡す。より長い読み取りと`readv`はIPCバッファを使用する。ゼロの要求は入力を待たない。無効なディスクリプタまたは不正なアクセスモードの場合、`EBADF`が返される。UARTが空の場合、サーバーはデバイス割り込みを有効にし、カーネル通知を待つ。[UARTドライバ](src/bin/posix-server.rs) · [アイドルとウェイクアップのチェック](../tests/console-read.py)

デフォルトでは、`read`は行末を待つ。DELは最後のバイトを消去し、Ctrl-Uは行をクリアし、Ctrl-Dは現在の行を終了するか、空行でゼロを返す。EnterはCRからLFに変換される。`read`または`readv`への各呼び出しは最大1行を返す。アプリケーションバッファに収まらなかった行の部分は次の呼び出しのために残る。行は最大255バイトのデータと終端バイトを保持する。カーネルがバッファへの書き込みを拒否した場合、行は読み取り可能なまま残る。[端末ディシプリン](src/terminal.rs) · [エミュレータチェック](../tests/terminal.py)

`tcgetattr`と`tcsetattr`はRustと[termios.h](include/termios.h)を介して利用できる。カノニカルモードでは、`ECHONL`は`ECHO`がオフでもラインフィードを出力し、`ECHO`と`ECHOK`の組み合わせは`VKILL`文字で行を消去した後にラインフィードを追加する。入力変換なしでバイト単位モードに切り替えるには、`c_iflag`と`c_lflag`をゼロにする。`TCSAFLUSH`は保存された行とUART受信キューをリセットする。

`tcsendbreak(fd, duration)`は端末ディスクリプタをチェックし、バックグラウンドプロセスに対して`SIGTTOU`の規則を適用する。標準コンソールはバイトストリームを送信するため、呼び出しは任意の`duration`に対してBREAKを送信せずに完了する。[POSIX tcsendbreak](https://man7.org/linux/man-pages/man3/tcsendbreak.3p.html)

`cfsetispeed`、`cfsetospeed`、`cfsetspeed`はローカルの`termios`構造体を変更する。成功した`tcsetattr`はそれを共有仮想コンソールに適用する。例えば、出力速度`B9600`の`cfsetispeed(&attrs, B0)`は入力速度を9600ボーに設定する。デフォルトでは両方の速度は38400ボーであり、`termios.h`から230400ボーまでの値が利用可能である。仮想UARTはバイトを即座に送信し、出力`B0`では交換を保持する。新しいフィールドは既存の32バイトABIの`c_cflag`にエンコードされる。古いアプリケーションからのリクエストは既に設定された速度を保持する。[Rust API](src/termios/speeds.rs) · [UART DCPU-32](../../docs/platform.ja.md#консоль-uart) · [ゲストチェック](src/bin/termios-speed-probe.rs)

`ICANON`と`IEXTEN`が有効な場合、`VWERASE`文字（デフォルトではCtrl+W）は末尾のスペースとタブを消去し、次に最後の単語を消去する。`c_cc[VWERASE]`のゼロはこのコマンドを無効にする。ERASE、KILL、またはEOFの前のバックスラッシュは、対応するバイトをアプリケーションに渡すことを可能にする。両方のフラグはブート時に有効になる。`stty -iexten`と`stty werase '^W'`はシェルで利用可能である。[POSIX汎用端末インターフェース](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap11.html) · [端末ディシプリン](src/terminal.rs)

同じモードでは、`VLNEXT`（デフォルトではCtrl+V）は次のバイトをそのまま入力する。これにより、Ctrl+C、Ctrl+S、CR、またはLFを現在の行に挿入できる。次のバイトは`ISTRIP`を通過し、残りの変換、シグナル、フロー制御、および行末認識はそれに対してスキップされる。入力リセットは保留中の`VLNEXT`アクションをキャンセルする。`stty lnext '^V'`を介して再割り当てするか、`stty lnext undef`を介して無効にできる。[Linux N_TTY](https://raw.githubusercontent.com/torvalds/linux/v6.12/drivers/tty/n_tty.c) · [ゲストテスト](src/bin/terminal-timing-probe.rs)

`ECHO`と`ECHOCTL`が有効な場合、データとして受信された制御ASCIIバイトは`^C`、`^[`、または`^?`として表示される。タブと通常のラインフィードは直接表示され、リテラルLFは`^J`として表示される。`ECHOE`はそのようなエコーの両方の文字を消去する。`ECHOCTL`はブート時に有効になり、`stty -echoctl`はバイト単位のエコーを復元する。この設定は入力の表示に影響する。[端末ディシプリン](src/terminal.rs) · [ゲストテスト](src/bin/terminal-timing-probe.rs)

`ISIG`により、`VQUIT`文字は制御端末のフォアグラウンドグループ全体に`SIGQUIT`を送信する。デフォルトではこれはCtrl+\ (バイト`0x1c`)である。プログラムは`c_cc[VQUIT]`に0を書き込むことで文字を変更または無効化できる。`VINTR`と`VSUSP`と同様に、`NOFLSH`フラグはシグナル配信時に蓄積された入力を保持する。[ゲストジョブ制御テスト](src/bin/foreground-probe.rs)

`isatty(fd)`はディスクリプタが端末に関連付けられているかどうかを判定する。Rustでは、開かれたファイルまたはパイプは`Ok(false)`を返し、クローズされたディスクリプタは`EBADF`を返す。Cでは、`isatty`は0を返し、`errno`をそれぞれ`ENOTTY`または`EBADF`に設定する。`tcgetsid(fd)`はプロセスの制御端末が属するセッションのSIDを返す。`setsid()`の後、継承されたコンソールディスクリプタは端末のままであり、`tcgetsid`は`ENOTTY`を返す。[POSIX isatty](https://pubs.opengroup.org/onlinepubs/9799919799/functions/isatty.html) · [POSIX tcgetsid](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tcgetsid.html)

`ctermid`は、stdinがリダイレクトされていても、現在のセッションの制御端末のパスを返す。制御端末がない場合、Rustは`Err(ENOTTY)`を返し、Cは空文字列を受け取る。Rustでは、`ttyname(fd, &mut buffer)`は開かれたデバイスのパス、例えば`/dev/console`または`/dev/pts/1`を書き込む。Cでは、`ttyname_r`は呼び出し元のバッファを対象とし、エラーコードを直接返す。`setsid()`の後、開かれたディスクリプタの名前は保持され、`/dev/tty`の新しいオープンは現在のセッションに依存する。`L_ctermid`と`TTY_NAME_MAX`のサイズには終端NULが含まれる。[POSIX ctermid](https://pubs.opengroup.org/onlinepubs/9799919799/functions/ctermid.html) · [POSIX ttyname](https://pubs.opengroup.org/onlinepubs/9799919799/functions/ttyname.html)

`getlogin()`と`getlogin_r()`は制御端末を通じてログイン名を返す。初期コンソール(SID 1)の場合、ゲストライブラリはファイルサービスを通じてファイル`/etc/console-login`を読み取る。ファイルはUID 0が所有し、グループとその他の書き込みは閉じられており、ASCII文字、数字、ドット、ハイフン、またはアンダースコアで構成される1つの名前を含む。PTYの場合、ライブラリは`/dev/tty`を開き、スレーブデバイス名とSIDを`utmpx`データベースのレコード`USER_PROCESS`と照合する。実効UID 0のログインプログラムはSIDを`ut_pid`に、デバイス名`pts/N`を`ut_line`に書き込む。読み取り時には`/dev/pts/N`も受け入れられる。ルックアップは`getutxent()`カーソルを移動しない。UIDの変更と標準記述子のリダイレクトはセッション名を保持する。制御端末がない場合、呼び出しは`ENXIO`を返し、ログインレコードがない場合は`ENOENT`を返す。Cでは、`getlogin_r`はエラーコードを直接返し、NUL用のスペースを必要とする。このサイズは`sysconf(_SC_LOGIN_NAME_MAX)`を通じて利用可能である。Rustでは`dcpu32_user::login::getlogin(&mut buffer)`を使用する。[実装](src/login.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getlogin.html)

`open()`と`openat()`は`O_NOCTTY`を受け付ける。セッションリーダーは、このフラグなしで空きPTYスレーブを開き、制御端末を取得できる。このセッションでの`/dev/tty`の後続のオープンは、9Pを介して同じスレーブストリームにアクセスする。`O_NOCTTY`では、オープンは現在のバインディングを保持する。制御端末がない場合、`open("/dev/tty", …)`は`ENXIO`を返す。通常ファイルの場合、フラグは無視される。[ゲストPTYチェック](tests/pty.c) · [POSIX open](https://pubs.opengroup.org/onlinepubs/9799919799/functions/open.html)

制御PTYの場合、バックグラウンド読み取りは`SIGTTIN`をチェックし、`TOSTOP`と設定制御を伴うバックグラウンド書き込みは`SIGTTOU`をチェックする。遅延された読み取り、書き込み、または設定制御が再開されると、マイクロカーネルはグループ状態を再チェックする。[規則と9Pルート](../9p.ja.md#экспорт-псевдотерминалов)

PTYスレーブでは、`tcdrain`、`TCSADRAIN`、`TCSAFLUSH`は保持されたエコーがマスター側に送信されるのを待つ。すでに読み取り可能なバイトは配信済みと見なされる。待機は元の開かれたPTYにバインドされる。`TCSAFLUSH`モードでは、未読の入力はエコーが送信された後、属性が変更される前に破棄される。[ゲストチェック](tests/pthread-pty-drain.c)

`tcgetwinsize`と`tcsetwinsize`は、行と列で論理コンソールサイズを読み取り、設定する。初期値は24行と80列のVT510画面に対応する。変更はこのコンソールの他のディスクリプタを介して即座に可視になり、フォアグラウンドグループに`SIGWINCH`を送信する。同じサイズを再度設定してもシグナルなしで通過する。バックグラウンドグループからの変更は`SIGTTOU`の規則に従う。論理サイズはゲストOSに保存される。物理ウィンドウサイズはエミュレータフロントエンドによって別途制御される。[POSIX tcgetwinsize](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tcgetwinsize.html) · [POSIX tcsetwinsize](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tcsetwinsize.html)

Cでは、`posix_devctl(fd, command, data, size, NULL)`は同じPOSIXサービス操作を介して端末を制御する。コマンド`DCPU32_DCMD_TCGETATTR`と`DCPU32_DCMD_TCSETATTR`は`struct termios`を使用し、`DCPU32_DCMD_TCGETWINSIZE`と`DCPU32_DCMD_TCSETWINSIZE`は`struct winsize`を使用する。属性の設定は即座に有効になる（`TCSANOW`）。構造体サイズ以上のサイズを渡す。関数はエラーコードを直接返し、`errno`を保持する。出力パラメータ`device_info`はこれらのコマンドでは使用されない。[ヘッダー](include/devctl.h) · [ゲストチェック](tests/devctl.c) サポートは`sysconf(_SC_DEVICE_CONTROL)`を介して確認できる。

入力時、`ISTRIP`は最上位ビットをクリアする。`IGNCR`はCRを破棄し、CRをLFに変換する`ICRNL`より優先される。`INLCR`は受信したLFをCRに変換する。すでに処理されたバイトは読み取りキューに入る。属性の変更は後続の受信に影響する。

`OPOST`では、`ONLCR`フラグはLFの代わりにCR LFを出力し、`OCRNL`はCRの代わりにLFを出力し、`ONOCR`は列ゼロのCRをスキップし、`ONLRET`はLFで列をリセットする。各置換は1回適用される。端末`write`、`writev`、および入力された文字のエコーはこれらの規則を使用する。デフォルトでは、`OPOST`はオフである。変換はゲストUARTの出力に適用される。実際のTTYに接続されている場合、`--console`はホスト自身の出力設定を保持する。[端末ディシプリン](src/terminal.rs) · [POSIX汎用端末インターフェース](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap11.html)

非カノニカルモードでは、`VMIN`はバイトしきい値を設定し、`VTIME`は10分の1秒単位で間隔を設定する。両方がゼロの場合、読み取りは利用可能なデータを即座に返す。`VMIN`がゼロの場合、タイマーは読み取りの開始時に始まり、入力なしで間隔が満了すると0が返される。正の`VMIN`の場合、読み取りはしきい値を待ち、ユーザーバッファのサイズによって制限される。`VTIME`も正の場合、最初のバイトがタイマーを開始し、後続のバイトがそれを再開する。間隔が満了すると、蓄積されたバイトが返される。`O_NONBLOCK`は優先され、キューが空の場合、`EAGAIN`を返す。

`tcflush(fd, TCIFLUSH)`は未読の入力を破棄する。これには行の残りとUARTキューが含まれる。`TCOFLUSH`は保留中の出力を破棄し、`TCIOFLUSH`は両方のキューをクリアする。仮想UARTはレジスタへの書き込みで送信を完了する。`tcdrain(fd)`、`TCSADRAIN`、`TCSAFLUSH`は受信した出力が送信または破棄されるまで待機する。`tcdrain`は遅延キャンセルをサポートする。既にシステムコンソール出力を待機している呼び出しは、別のスレッドが記述子番号を閉じて再利用しても、送信後に完了する。同じプロセスのスレッドからの呼び出しは独立して待機するため、1つのスレッドをキャンセルしても他の待機は解放されない。コンソールから読み取る場合、待機中のスレッドは、別のスレッドがその番号を閉じたり再利用したりしても、呼び出しが完了するまでオープン記述を保持する。[ワーカースレッドからの読み取り](tests/pthread-cancel-console-read.c) 出力が停止すると、ワーカースレッドは保存されたバイト部分と元のオープン記述で待機する。キャンセルはその部分を書き込まずに待機を解放する。[ワーカースレッドからの書き込み](tests/pthread-cancel-console-write.c) [ゲストチェック](tests/pthread-cancel-terminal.c) バックグラウンドグループからのキュー管理は`tcsetattr`と同じ規則で`SIGTTOU`を使用する。グループがシステムコンソール出力を待機中にバックグラウンドになった場合、マイクロカーネルは`tcdrain`を完了する前にチェックを繰り返し、属性を変更して書き込む。書き込みには`TOSTOP`の現在値が使用される。[ゲストチェック](tests/console-job.c) ワーカースレッドは属性の読み取りと変更、ウィンドウサイズの変更、および`tcflow`、`tcflush`、`tcsendbreak`の呼び出しができる。`TCSADRAIN`および`TCSAFLUSH`モードでは、サービスは呼び出し時にチェックされた属性を保存し、別のスレッドが記述子番号を再利用しても、出力後に元の端末に適用する。`TCSAFLUSH`は適用前に未読の入力をクリアする。[遅延属性変更](tests/pthread-terminal-attrs.c) [ワーカースレッドからの制御](tests/pthread-terminal-controls.c) [Cヘッダー](include/termios.h) · [POSIX tcflush](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tcflush.html) · [POSIX tcdrain](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tcdrain.html)

`tcflow(fd, TCOOFF)`は出力を一時停止し、`TCOON`はそれを再開する。`IXON`が有効な場合、入力`VSTOP`と`VSTART`（デフォルトではCtrl+SとCtrl+Q）は出力を停止および再開する。`IXANY`は通常の入力バイトが`VSTOP`からの一時停止を解除することを可能にする。アプリケーションの一時停止は`TCOON`によって解除される。`TCIOFF`と`TCION`は設定されたバイト`VSTOP`と`VSTART`を即座にUARTに送信する。一時停止中、通常の書き込みは待機し、`O_NONBLOCK`は`EAGAIN`を返し、`poll`は`POLLOUT`を解放する。エコーは別途、最大1024バイトまで蓄積される。[POSIX tcflow](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tcflow.html)

`IXOFF`が有効な場合、ターミナルは入力キューに768バイトが溜まると自動的に`VSTOP`を送信し、キュー内の残りが256バイト以下になると`VSTART`を送信します。制御バイトは通常出力の一時停止中でもUARTを直接通過します。カノニカルモードでは、エディタがまず利用可能な文字を処理し、未完成の行が区切り文字を受け取れるようにします。モードが無効な場合、ターミナルは以前に送信側を停止していたなら保存された`VSTART`を送信します。フロー制御は、送信側が送信されたバイトに応答することを前提としています。[Terminal discipline](src/terminal.rs) · [POSIX General Terminal Interface](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap11.html)

POSIXサービスはUARTとタイムアウトを単一のイベントループで受け付けます。属性バッファは29バイトを占めます。アラインメントを含むC構造体`termios`のサイズは32バイトです。Cアプリケーションをビルドする際は、同じバージョンのヘッダーとライブラリを使用してください。サーバーは以前のバッファ長や短いリクエストを受け付け、それらに欠けているフィールドを保持します。バッファリクエストでは、ヘッダーのビット31を設定したクライアントが`ECHOCTL`を利用できます。[Protocol](src/protocol.rs) · [Terminal handler](src/server/terminal_io.rs)

<a id="файлы-на-диске"></a>

<a id="files-on-disk"></a>

## ディスク上のファイル

通常ファイルを含むディレクトリからボリュームを構築し、アプリケーションのブートイメージに接続します。

```sh
tar --format=ustar -C root-files -cf target/os/files.ustar .
target/release/dcpu32 run target/os/system.bin 500000 --ram-mib 16 --disk-ro target/os/files.ustar
```

アプリケーションは`open(path, O_RDONLY)`を介してファイルを開き、`read`または`lseek`を呼び出します。絶対パスはボリュームのルートから、相対パスはプロセスの作業ディレクトリから始まります。アーカイブ内のネストしたディレクトリをたどるには、それらのディレクトリのエントリが必要です。ファイル位置は64ビットです。EOF では、読み取りはゼロを返します。ルートボリューム`ustar`は読み取りに利用できます。[ボリューム形式](src/archive.rs)

9バイト以上の通常ファイルを読み取る場合、ライブラリは最大4096バイトのブロックでデータを転送します。クライアントは、要求の間だけカーネルが選択したバッファに応答を書き込むことを許可します。カーネルはアドレス、権限、ページ境界を検査し、サーバは正常に書き込まれたバイト数だけファイル位置を進めます。短い読み取りはレジスタ応答を使用します。[読み取りクライアント](src/client.rs) · [エンドツーエンドバッファテスト](../tests/file-io.py)

<a id="запись-в-tmp"></a>

<a id="writing-to-tmp"></a>

## /tmp への書き込み

`/tmp`はディスクを接続しなくても利用できるRAMボリュームです。アーカイブにその名前のエントリが含まれていても、パス`/tmp`を占有します。Rustでは、`open_mode(b"/tmp/note", O_CREAT | O_RDWR, 0o640)`経由でファイルを開き、次に`write(fd, b"hello")`、`lseek(fd, 0, SEEK_SET)`、`read`を呼び出します。Cでは、作成モードは`<fcntl.h>`の`open`への第3引数として渡されます。

`<fcntl.h>`の`creat(path, mode)`は書き込み専用でファイルを開き、`umask`に従って作成するか、既存ファイルをゼロに切り詰めます。シンボリックリンクは通常のパス検索で解決されます。Rustでは、同じ操作が`open_mode(path, O_WRONLY | O_CREAT | O_TRUNC, mode)`経由で行われます。[Guest check](src/bin/tmpfs-probe.rs) · [POSIX creat](https://pubs.opengroup.org/onlinepubs/9799919799/functions/creat.html)

`O_CREAT`付きの`O_EXCL`は作成時に存在を確認し、`O_TRUNC`は書き込み用に開かれたときに長さをゼロに設定し、`O_APPEND`は各書き込みでファイルの末尾を選択します。`O_APPEND`フラグはオープン記述に保存され、`fcntl`経由で変更されます。ファイルの末尾を越えて書き込むと、隙間はゼロで埋められます。

通常ファイルへの単一の書き込みは、最大4096バイトを転送します。より大きなバッファの場合は、返されたカウントの次のバイトから続行してください。カーネルは 1 回の要求の権限でブロックされたクライアントのアドレス空間からデータを読み取り、サーバは正常なコピーの後にデータを変更します。

`ftruncate(fd, length)`は、書き込み用に開いたファイルのサイズを変更し、その位置を保持します。サイズを増やすと、新しいバイトはゼロとして読み取られます。`unlink(path)`はファイル名を削除します。すでに開いているディスクリプタはデータへのアクセスを保持します。最後の名前が削除された後、`fstat`は`st_nlink = 0`を返します。ボリュームに空きがあれば、名前を再び作成できます。名前のないファイルスロットは、最後のディスクリプタが閉じられ、`execve`でのファイルの読み取りが完了した後に利用可能になります。Rust では関数は`dcpu32_user`によって提供され、C では`<unistd.h>`で宣言されています。

`fsync(fd)`と`fdatasync(fd)`は要求をファイルサーバに渡します。exFAT の場合、`Tfsync`はバッファされたセクタを媒体にフラッシュします。クラスタの書き込みとそのメタデータは単一の永続化シーケンスを形成するため、この操作は両方の種類のデータに作用します。[exFAT ゲストチェック](../9p.ja.md#корень-exfat)

`link(old, new)`は既存のファイルに名前を追加します。その名前は共通の`st_ino`を共有し、`st_nlink`はその数を示します。`unlink`はこのカウンタをデクリメントします。名前変更では、`rename(old, new)`は既存の宛先名をアトミックに置き換えます。両方の名前がすでに同じファイルを指している場合、それらは保持されます。置き換えられたファイルの開いているディスクリプタは、そのデータの読み取りを続けます。`/tmp`とルートボリュームの間の通常ファイルに対する操作は`EXDEV`を返します。C では、`link`は`<unistd.h>`で宣言され、`rename`は`<stdio.h>`で宣言されています。

`mkdir(path, mode)`は空のディレクトリを作成します。`rmdir(path)`は空のディレクトリを削除します。削除後、`st_nlink = 0`付きのメタデータは開いているディスクリプタで利用可能になり、列挙は直ちにディレクトリの終端を返します。`rename`はサブツリーを移動し、空のディレクトリを置き換えることができます。ディレクトリを自身に移動する試み、空でないディレクトリを置き換える試み、または子孫パスを制限より長くする試みは、名前が変更される前に失敗します。C では、`mkdir`は`<sys/stat.h>`で宣言され、`rmdir`は`<unistd.h>`で宣言されています。

ボリュームはルート`/tmp`に加えて64個の名前と16個のディレクトリを保持します。1つのファイルには最大32個のハードリンクを作成できます。通常ファイルとシンボリックリンクは16個のスロットを共有し、各スロットは64 KiBです。名前のないオブジェクトは、ディスクリプタ、作業ディレクトリ、または`execve`の準備によって使用中である間、制限に数えられます。データは再起動で消えます。[Guest example](src/bin/tmpfs-probe.rs) · [Internal volume](src/tmpfs.rs)

開いているファイルまたはディレクトリに対する`statvfs("/tmp")`と`fstatvfs`は、エクスポート`shm`と`sem`を含む共有 tmpfs プールの状態を示します。1 ブロックは64 KiB のスロットに対応します。ディレクトリは inode を消費し、ファイルは inode とブロックを消費します。9P プロファイルでは、POSIX サービスは`Tstatfs`を介してプール所有者にこれらのカウンタを要求します。

`/dev`、そのデバイス、および標準端末ディスクリプタ`statvfs`と`fstatvfs`の場合、デバイスエクスポートから`Tstatfs`を要求します。`f_files`フィールドにはルートと公開されたデバイスが含まれます。エクスポートはストレージ容量ゼロと`ST_RDONLY | ST_NOSUID`フラグを報告します。キャラクタデバイスへのアクセスは、依然として各デバイスの権限によって決定されます。

ustar の場合、`statvfs`と`fstatvfs`は512バイトのセクタ単位のブロックデバイス容量、空きブロックゼロ、および`ST_RDONLY`フラグを示します。統計はアーカイブをスキャンしないため、ファイル数はゼロです。両方のブートプロファイルは同じ計算を使用し、9P プロファイルは`Tstatfs`を介して応答を受け取ります。

exFAT が`/storage/data`にマウントされている場合、仮想ディレクトリ`/`と`/storage`は容量ゼロと`ST_RDONLY`を報告します。それらの`f_files`は名前空間自体のディレクトリのみを数えます。`/storage/data`またはその内容への要求は、exFAT ボリュームの統計を返します。

マウントされたボリュームのルートの書き込みモードを決定するために、POSIX サービスは`Tgetattr`を介して Qid、アクセスモード、UID、GID のみを要求します。9P 応答からの長さが`off_t`に収まらない場合でも、権限と識別子は読み取ることができます。通常の`stat()`は、長さと他の要求されたフィールドの表現可能性を検査します。[属性デコード](src/ninep/attributes.rs)

`<sys/ipc.h>`の`ftok(path, id)`は、デバイス識別子、inode、および`id`の下位バイトからキーを構築します。同じファイルへのシンボリックリンクとハードリンクは同じキーを生成します。異なるファイルのキーが一致する場合があります。DCPU-32は、`id`の下位バイトがゼロの場合に`EINVAL`を返します。9P経由では、呼び出しは選択的属性を使用するため、大きなファイルサイズだけではキーの取得を妨げません。Rustでは、呼び出しは`dcpu32_user::stat::ftok`として利用できます。[POSIX ftok](https://pubs.opengroup.org/onlinepubs/9799919799/functions/ftok.html)

Rust 関数`mount_points`は、ブート名前空間の絶対マウントポイントのリストを返します。各パスは NUL で終わります。完全なリスト用のバッファには`statvfs::MOUNT_POINTS_MAX`を使用してください。バッファがリストより短い場合、呼び出しは`ERANGE`を返します。ブートファイルサーバの場合、POSIX サービスはローカル 9P 拡張を介してボリュームパスと`/proc`の存在を要求します。要求`Tbootmount`（218）はルート`fid[4]`を受け入れ、応答`Rbootmount`（219）は`proc[1]`フラグとルートからの相対パスを 9P 文字列として返します。空文字列は`/`のボリュームを表します。

アーカイブタスクが完了した後、`mount_points`は POSIX サービスが認識しているポイントを返します。ユーティリティ`df`は実行中の`/dev`を表示し、利用できないボリュームへの要求からのエラーを報告できます。

<a id="перечисление-каталога"></a>

<a id="directory-enumeration"></a>

## ディレクトリ列挙

`open(path, O_RDONLY | O_DIRECTORY)`経由でディレクトリを開きます。Rustでは、エントリのスライスを`read_dir(fd, &mut entries, 0)`に渡します。関数は埋められたエントリの数を返します。Cでは、`<dirent.h>`の関数`posix_getdents`がバイト数を返します。エントリは784バイトを占め、`d_reclen`フィールドにはそのサイズが含まれ、`d_name`には終端ゼロ付きの名前が含まれます。バッファは少なくとも1つのエントリを保持する必要があります。ゼロはディレクトリの終わりを意味します。

`.`と`..`の後には、直接の子ファイルとディレクトリが続きます。アーカイブエントリは`ustar`ヘッダの順序で来ます。ボリュームは一意のパスを含む必要があります。ルートでは、アーカイブエントリの後に、マウントポイント`tmp`が出力されます。`d_ino`と`d_type`フィールドは、`DT_FORCE_TYPE`フラグを含むこれらのエントリのメタデータに対応します。同じプロセスのスレッドは、重複したディスクリプタを介する場合も含め、開いているディレクトリの位置を共有します。また、`fork`をまたいで保持されます。呼び出し`lseek(fd, 0, SEEK_CUR)`は位置を返し、`lseek(fd, pos, SEEK_SET)`はゼロまたは同じ開いているディレクトリの保存された位置を受け入れます。`read`を介したディレクトリの通常の読み取りは`EISDIR`を返します。[Rust 例](src/bin/file-probe.rs) · [C ヘッダ](include/dirent.h)

<a id="метаданные-файлов"></a>

<a id="file-metadata"></a>

## ファイルメタデータ

Rust の`stat(path)`と C の`stat(path, &info)`は、新しいディスクリプタを開かずに通常ファイルとディレクトリのメタデータを返します。`fstat`は開いているディスクリプタを受け入れ、コンソールとパイプでも機能します。アーカイブファイルの場合、`st_ino`はボリューム上のヘッダの位置によって決定され、`st_mode`、所有者、グループ、変更時刻は`ustar`から読み取られます。アクセス時刻とステータス変更時刻は、1 秒精度でアーカイブ内のファイルの変更時刻から代用されます。ルート、コンソール、匿名パイプは合成識別子とメタデータを受け取ります。

ハードリンクは`/tmp`に対して作成できます。不変ボリュームでは、以前に書き込まれた通常ファイルまたはシンボリックリンクへの`ustar`ハードリンクエントリは、同じ inode、属性、データを使用します。`st_nlink`はアーカイブ内のオブジェクトのすべての有効な名前を含みます。9P プロファイルでは、これらの名前は単一の Qid を持ち、`LINK_MAX`はボリュームのセクタ数に基づく上限を報告します。[POSIX ustar 形式](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/pax.html) · [ゲストチェック](../tests/file-io.py)

結果はカーネルが検査するバッファを介して渡されます。構造体`stat`は104バイトを占め、64ビットのサイズ、ファイル番号、秒を使用します。エミュレータ上のチェックは`stat`と`fstat`の結果を比較し、ディスクリプタテーブルを使い果たした状態で`stat`を繰り返します。[Rust 構造体](src/stat.rs) · [C ヘッダ](include/sys/stat.h) · [呼び出し例](src/bin/file-probe.rs)

<a id="временные-метки-файлов"></a>

<a id="file-timestamps"></a>

## ファイルタイムスタンプ

`utimes(path, times)`はCでは`<sys/time.h>`から`struct timeval[2]`を、Rustでは`Option<[Timeval; 2]>`を受け付けます。呼び出しはシンボリックリンクをたどり、既存の操作`utimensat`のためにマイクロ秒をナノ秒に変換します。範囲0–999999外の`tv_usec`の値は、タイムスタンプを変更せずに`EINVAL`を返します。`NULL`または`None`は、書き込み権限チェック付きで両方のタイムスタンプを現在時刻に設定します。[Client implementation](src/client.rs) · [POSIX utimes](https://pubs.opengroup.org/onlinepubs/9799919799/functions/utimes.html)

`lseek(fd, offset, SEEK_DATA)`は最も近いデータ位置をシークし、`SEEK_HOLE`はゼロとして読み取り可能な最も近い領域をシークします。C では、これらの定数は`<unistd.h>`で宣言されています。オフセットはファイルの先頭から指定されます。ファイルの末尾またはそれを超える位置からの要求は`ENXIO`を返します。`SEEK_DATA`に対して指定位置の後にデータがない場合も、同じコードが返されます。エラーはオープン記述の以前の位置を保持します。tmpfs とアーカイブでは、仮想ホールはファイルの末尾から始まります。exFAT では、サーバは未初期化の末尾も認識します。[POSIX lseek](https://pubs.opengroup.org/onlinepubs/9799919799/functions/lseek.html) · [9P プロトコル](../9p.ja.md)

`futimens(fd, times)`は開いているファイルのアクセス時刻と変更時刻を更新します。`utimensat(dirfd, path, times, flags)`はディレクトリ`dirfd`を基準にパスを解決します。`AT_SYMLINK_NOFOLLOW`フラグ付きの場合、呼び出しはシンボリックリンク自体のタイムスタンプを変更します。Rustでは`Some([atime, mtime])`を、Cでは`<sys/stat.h>`の2つの`struct timespec`の配列を渡します。明示的なタイムスタンプは符号付き64ビットの秒とナノ秒をサポートします。ワーカーpthreadは、そのプロセスのディスクリプタと権限で両方の関数を呼び出せます。

Rust の `None` と C の `NULL` は、どちらも両方のタイムスタンプを現在時刻に設定します。個別のタイムスタンプには、`tv_nsec` で `UTIME_NOW` または `UTIME_OMIT` を使用します。所有者と特権プロセスは任意の値を設定できます。書き込み権限があれば、両方のタイムスタンプを現在時刻に設定するのに十分です。両方のタイムスタンプが `UTIME_OMIT` とマークされている場合、パスまたはディスクリプタを解決した後に変更はスキップされます。

`/tmp` では、変更が成功すると `CLOCK_REALTIME` に従って `st_ctim` が更新されます。9P プロファイルでは、tmpfs サーバーが `Tsetattr` に従って更新を実行し、`Tgetattr` を介してラベルを返します。アーカイブルートは読み取り専用です。tmpfs は、ファイル、ディレクトリ、またはリンクを作成するときに 3 つのラベルを公開します。読み取りはアクセス時刻を更新します。書き込みと切り詰めは変更時刻とステータス変更時刻を更新します。権限、所有者、リンク数の変更はステータス変更時刻を更新し、名前の変更も親ディレクトリにマークされます。[9P architecture](../9p.ja.md) · [Guest example](src/bin/tmpfs-probe.rs)

<a id="рабочий-каталог"></a>

<a id="working-directory"></a>

## 作業ディレクトリ

POSIX サービスはディレクトリとディスクリプタを PID ごとに格納します。`stat`と`chdir`のパス部分は、スロット世代付きでタスク識別子にバインドされます。これにより、共有名前空間への要求をインターリーブし、結果を特定のタスクのバッファに返すことができます。[POSIX サービスディスパッチャ](src/server.rs)

ブロッキング FIFO オープンは、呼び出し元タスクの代理として第 2 の端を待ちます。サービスはオープンが完了したときにディスクリプタを共有テーブルに追加します。その時点でテーブルが満杯の場合、オープンは`EMFILE`を返します。キャンセルは待機中の FIFO 端を解放します。[ディスクリプタテーブル](src/descriptors.rs)

複数の IPC メッセージを介した書き込みを含む、パイプの遅延読み取りと書き込みは、元のオープン記述への参照を保持します。別のタスクでディスクリプタ番号を閉じたり再利用したりしても、すでに開始された操作はリダイレクトされません。[ストリーム I/O 処理](src/server/pipe_io.rs)

`/tmp`では、作業ディレクトリはオブジェクト識別子によって決定されます。ディレクトリが移動された後、`getcwd`は新しいパスを返します。作業ディレクトリが削除された後、`getcwd`と相対パス検索は`ENOENT`を返します。絶対`chdir`と`cd`は、削除されたディレクトリから脱出することを可能にします。

起動時、プロセスの作業ディレクトリは`/`です。Rustでは、パスでディレクトリを変更するには`chdir(b"/bin")`を呼び、開いているディレクトリのファイルディスクリプタで変更するには`fchdir(fd)`を呼びます。`getcwd(&mut [0; CWD_MAX])`は絶対パスのバイト列を返します。パスの後にバッファへゼロバイトが書き込まれます。Cでは同じ関数が`<unistd.h>`で宣言され、`getcwd(buf, size)`は成功時に`buf`を返します。サイズがゼロの場合は`EINVAL`となり、終端文字と合わせて領域が不足する場合は`ERANGE`となります。

`fork` はディレクトリのコピーを子に渡し、`execve` はそれを保持します。相対的な `open`、`stat`、`execve` は単一の [resolver](src/pathname.rs) を使用します。`..` を処理する前に中間コンポーネントをチェックします。ディレクトリ変更エラーが発生すると、以前の値が残ります。入力 `PATH_MAX` とバッファ `CWD_MAX` は、先頭の `/` と終端文字を含めて 1024 バイトを構成します。[Guest example](src/bin/file-probe.rs) · [C ABI](include/unistd.h)

<a id="пути-относительно-дескриптора"></a>

<a id="paths-relative-to-a-descriptor"></a>

## ファイルディスクリプタに対する相対パス

RustとCでは、`openat`、`fstatat`、`mkdirat`、`unlinkat`、`renameat`、`linkat`が利用できます。相対パスの場合、開いているディレクトリのファイルディスクリプタ、または作業ディレクトリから検索を開始するには`AT_FDCWD`を渡します。絶対パスの場合、ファイルディスクリプタは無視されます。`renameat`と`linkat`では、この規則が各パスに個別に適用されます。

```rust
let dir = open(b"/tmp", O_RDONLY | O_DIRECTORY)?;
let fd = openat(dir, b"report", O_CREAT | O_RDWR, 0o640)?;
let info = fstatat(dir, b"report", 0)?;
close(fd)?;
close(dir)?;
```

名前変更は、開いているディスクリプタのディレクトリへのバインディングを保持します。ディレクトリが削除された後、そのディスクリプタに対する相対ルックアップは `ENOENT` を返します。これは、同じ名前の新しいディレクトリが作成された後でも同様です。`AT_REMOVEDIR` を伴う `unlinkat` は空のディレクトリを削除します。

Cでは、`openat`は[fcntl.h](include/fcntl.h)で宣言され、`O_CREAT`で作成モードを受け取ります。`mkdirat`と`fstatat`は[sys/stat.h](include/sys/stat.h)で、`renameat`は[stdio.h](include/stdio.h)で、`linkat`と`unlinkat`は[unistd.h](include/unistd.h)で宣言されます。2つのディレクトリを使った完全なシナリオは[tmpfs-probe.rs](src/bin/tmpfs-probe.rs)にあります。

<a id="символьные-ссылки"></a>

<a id="symbolic-links"></a>

## シンボリックリンク

ワーカー pthread はディレクトリの作成、エントリの名前変更と削除、ハードリンクとシンボリックリンクの作成、およびシンボリックリンクのターゲットの読み取りを行えます。`*at`系の関数はプロセス共有テーブルのファイルディスクリプタを受け取ります。最後の名前を削除しても、開いているファイルディスクリプタを通じて内容へのアクセスは保持されます。[ゲストのチェック](src/bin/semaphore-probe.rs)

Rustの`symlink(b"report", b"/tmp/latest")`は`/tmp`にリンクを作成します。Cでは同じ呼び出しは`symlink("report", "/tmp/latest")`のようになります。相対ターゲットはリンクのディレクトリから解決されるため、`open(b"/tmp/latest", O_RDONLY)`は`/tmp/report`を開きます。`symlinkat(target, dirfd, path)`はファイルディスクリプタで作成先ディレクトリを選択します。`ustar`ディスクからのシンボリックリンクも検索時に解決され、読み取りに利用できます。

`readlink` と `readlinkat` はターゲットのバイトを書き込み、その数を返します。バッファが短い場合、ターゲットの先頭部分が返されます。ゼロ終端文字は追加されません。長さゼロのバッファでの呼び出しは 0 を返し、書き込み可能なファイルシステム上でリンク自体のアクセス時刻を更新します。`AT_SYMLINK_NOFOLLOW` を伴う `lstat` と `fstatat` は、型 `S_IFLNK` とターゲット長を返します。ディレクトリ一覧では、リンクの型は `DT_LNK` です。

`O_NOFOLLOW` を伴う `open` は、最後のコンポーネントがリンクを指す場合に `ELOOP` を返します。`O_CREAT | O_EXCL` は、存在しないファイルへのリンクであっても `EEXIST` を返します。`AT_SYMLINK_FOLLOW` を伴わない `rename`、`unlink`、`linkat` はリンク自体を操作します。中間コンポーネントの場合、ルックアップは常にリンクをたどります。制限は、`/tmp` でルックアップあたり 40 回の走査とターゲットあたり 257 バイトです。空のターゲットは文字列として保存され、走査時に `ENOENT` を生成します。[Path lookup](src/pathname.rs) · [Guest test](src/bin/tmpfs-probe.rs)

`mkfifo(path, mode)`と`mkfifoat(dirfd, path, mode)`はRustで、またCでは`<sys/stat.h>`経由で利用できます。これらは`umask`と親ディレクトリのパーミッションを考慮して、tmpfsとexFAT上にFIFOを作成します。`stat`は型`S_IFIFO`を示し、`read_dir`と`posix_getdents`は`DT_FIFO`を示します。

XSI呼び出し`mknod(path, S_IFIFO | mode, 0)`と`mknodat(dirfd, path, S_IFIFO | mode, 0)`は同じ作成経路を使用します。相対パスの場合、`mknodat`は`dirfd`から名前を解決します。実装はFIFOの移植可能な形式を受け付け、アクセスパーミッションマスク`0777`を適用します。`/tmp`および書き込み可能なexFAT上では、特権プロセスは`S_IFCHR`または`S_IFBLK`も作成できます。`st_rdev`フィールドは上位16ビットにメジャーを、下位16ビットにマイナーを格納します。`/tmp`内またはexFAT上の、型`S_IFCHR`と番号`/dev/null`、`/dev/urandom`、または`/dev/tty`を持つノードは、9P経由で対応するデバイスにアクセスします。番号`/dev/tty`を持つノードは現在のセッションの制御端末を開き、セッションに端末がない場合は`ENXIO`を返します。`fstat`と`fchmod`はそのファイルシステム内のノードのinodeにアクセスします。その他の番号とブロックノードの場合、オープンは`ENXIO`を返します。`S_IFDIR`と`S_IFREG`の場合は`EPERM`が返されます。[POSIX mknodとmknodat](https://pubs.opengroup.org/onlinepubs/9799919799/functions/mknod.html)

`open` と `openat` は反対側の端が開くのを待つ。`O_NONBLOCK` を伴う場合、リーダーは即座に開き、ライターはリーダーが存在しない場合に `ENXIO` を受け取る。FIFO に対する `O_RDWR` は `EINVAL` を返す。`O_NONBLOCK` 状態は開いているファイル記述に属し、`dup` と `fork` をまたいで保持される。FIFO は `read`、`write`、`readv`、`writev`、`poll`、`select` をサポートする。`lseek` は `ESPIPE` を返す。エンドツーエンドテストは `make -C os check` を介して、`/tmp` への直接アクセスと 9P アクセスで実行される。[ゲストクライアント](src/client.rs) · [FIFO テスト](src/bin/fifo-probe.rs) · [9P プロファイル](../9p.ja.md#загрузочное-пространство-имён)

<a id="учётные-данные-и-права-файлов"></a>

<a id="credentials-and-file-permissions"></a>

## 資格情報とファイルパーミッション

`setreuid`と`setregid`は実IDと実効IDを変更し、フィールドを飛ばすために`-1`を受け付けます。実IDが明示的に渡された場合、または明示的に設定された実効IDが元の実IDと異なる場合、保存IDは新しい実効IDになります。したがって、実効IDのみを実IDに切り替えると、保存IDへ戻る能力が保持されます。両方のIDを明示的に実IDと等しく設定すると、この能力は失われます。非特権プロセスは、実UIDを現在の実効UIDに、実GIDを現在の保存GIDに変更できます。補助グループは保持されます。[権限モデル](src/credentials.rs) · [POSIX setreuid](https://man7.org/linux/man-pages/man3/setreuid.3p.html) · [POSIX setregid](https://man7.org/linux/man-pages/man3/setregid.3p.html)

`getresuid`と`getresgid`は実ID、実効ID、保存IDを単一のIPCリクエストで返します。`setresuid`と`setresgid`は資格情報を変更する前に3つの値すべてを検査します。値`(uid_t)-1`または`(gid_t)-1`は対応するフィールドを保持します。非特権プロセスは元の三つ組の値のみを使用でき、`EPERM`エラー時は完全に変更されません。パーミッションの検査とPOSIXサービスを通じたファイル作成（9Pプロファイル内を含む）では実効IDが使用されます。Cインターフェースは`<unistd.h>`で宣言され、Rustのゲッターは`[u32; 3]`を返します。[権限モデル](src/credentials.rs) · [ゲストのチェック](src/bin/tmpfs-probe.rs) · [XSI UID/GID呼び出し](https://man.openbsd.org/setresuid.2)

ワーカースレッドは、自身のプロセスの実UID、実効UID、保存UIDとGID、および`getgroups`経由でその補助グループを読み取れます。ワーカースレッドからの`chmod`、`chown`、およびそれらのファイルディスクリプタベースとディレクトリ相対の変種では、POSIXサービスは同じプロセスの実効パーミッションを検査します。ファイルまたは親ディレクトリのファイルディスクリプタは、プロセス共有ファイルディスクリプタテーブルから取得されます。

ブートアプリケーションはUIDとGID0および作成マスク0000で開始します。`getuid`と`getgid`は実識別子を返し、`geteuid`と`getegid`は実効識別子を返します。特権プロセスにおける`setuid`と`setgid`は実識別子、実効識別子、保存識別子を変更します。`seteuid`と`setegid`は実効識別子を変更します。実効UIDが0と異なる場合、実識別子または保存識別子のみを選択できます。`fork`は資格情報とマスクを継承します。`execve`の成功時、実効識別子が保存識別子にコピーされます。

ディレクトリの検索、読み取り、書き込み、実行のパーミッションは実効識別子に対して検査されます。グループパーミッションの検査では実効GIDと補助グループが考慮されます。新しいファイルはプロセスの実効UIDとGID、および`umask`を考慮したモードを受け取ります。`S_ISGID`を持つディレクトリでは、新しいエントリはディレクトリのGIDを継承し、サブディレクトリはさらに`S_ISGID`ビットを継承します。名前の追加、削除、名前変更には親ディレクトリの書き込みパーミッションが必要です。`S_ISVTX`を持つディレクトリでは、エントリの所有者、ディレクトリの所有者、および特権プロセスがエントリを削除および置換できます。

`/tmp`では、所有者と特権プロセスが`chmod`、`fchmod`、`fchmodat`経由でモードを変更できます。すでに開いているファイルは、`chmod`と識別子の変更の後も、オープン時に許可されたアクセスモードを保持します。`O_SEARCH`ファイルディスクリプタは、開いているディレクトリからの`*at`操作と、そのパーミッション変更後の`fchdir`を許可します。そのようなファイルディスクリプタを通じたディレクトリ一覧は`EBADF`を返します。

特権プロセスは`setgroups`経由で最大8つの補助グループを設定します。`getgroups`はこのリストを返し、`getegid`は実効GIDを別途報告します。Rustでは、`getgroups(&mut [])`が必要な配列サイズを返します。Cでは同じリクエストは`getgroups(0, NULL)`のようになります。`fork`と`execve`はグループリストを保持します。

`/tmp`では、ファイルのUIDは特権プロセスによって変更されます。ファイルの所有者は、そのグループを自身の実効GIDまたは補助グループの1つに変更できます。`chown`はシンボリックリンクをたどり、`lchown`はリンク自体の所有者を変更します。`fchown`は開いているファイルディスクリプタを受け取り、`fchownat`はディレクトリのファイルディスクリプタからパスを解決し、`AT_SYMLINK_NOFOLLOW`をサポートします。Rustの値`u32::MAX`、またはCの`(uid_t)-1`と`(gid_t)-1`は、対応する識別子を保持します。

`access(path, R_OK | W_OK)` は呼び出し時に権限をチェックします。存在を確認するには、`F_OK` を渡します。フラグなしの `access` と `faccessat` は、パス全体に対して実 UID と GID を使用します。`AT_EACCESS` を伴う `faccessat` は実効識別子を使用します。ワーカー pthread から呼び出された場合も同じ規則が適用されます。

Rustでは、関数は`dcpu32_user`によってエクスポートされます。Cでは、識別子と`access`の操作は[unistd.h](include/unistd.h)で、`setgroups`は[grp.h](include/grp.h)で、ファイルモードと`umask`は[sys/stat.h](include/sys/stat.h)で、`O_SEARCH`と`AT_EACCESS`は[fcntl.h](include/fcntl.h)で宣言されます。`fchmodat(dirfd, path, mode, AT_SYMLINK_NOFOLLOW)`はtmpfsおよび書き込み可能なexFAT上でシンボリックリンク自体のモードと`ctime`を変更します。パーミッションはリンクの所有者に対して検査され、ターゲットのメタデータは保持されます。リンクのモードは`lstat()`経由で見え、ターゲットへのたどりには影響しません。[アクセス規則](src/credentials.rs) · [ゲストのチェック](src/bin/tmpfs-probe.rs)

<a id="денежное-форматирование"></a>

<a id="monetary-formatting"></a>

### 通貨の書式設定

`<monetary.h>` をインクルードし、`strfmon(buffer, sizeof buffer, "%(n", amount)` を呼び出します。C/POSIX ロケールでは、`%n` と `%i` の両方の形式が、通貨記号なし、グループ区切りなしで数値を出力します。デフォルトでは、小数点以下 2 桁が出力されます。`ru_RU.UTF-8` では、`%n` は `₽` 記号付きで金額を出力し、`%i` は `RUB` コードを使用します。通貨区切りはカンマで、3 桁のグループは U+00A0 スペースで区切られます。`^` フラグはグループ化を無効にし、`!` は通貨記号を削除します。`strfmon_l` はロケールディスクリプタを受け付けます。例えば `newlocale(LC_MONETARY_MASK, "ru_RU.UTF-8", NULL)` から取得したものです。バッファが不足している場合、関数は `E2BIG` を伴う `-1` を返します。[Header](include/monetary.h) · [Guest check](tests/monetary.c)

<a id="расширение-слов-оболочки"></a>

<a id="shell-word-expansion"></a>

### シェルの単語展開

[<wordexp.h>](include/wordexp.h) の `wordexp()` は単語のリストを解析し、引用、変数置換、算術規則を適用し、現在のディレクトリからファイルパターンを展開します。解析前に、コマンド置換を無効にする必要がある場合は `WRDE_NOCMD` を設定します。`WRDE_DOOFFS` は結果の先頭に null ポインタを予約し、`WRDE_APPEND` は単語を追加し、`wordfree()` は結果全体を解放します。

遅延キャンセルは、出力の読み取りとシェルの待機時に有効になります。ライブラリはパイプの自身の端を閉じ、一時バッファを解放し、シグナルが配送された場合はステータスを待つ間に自身のシェルを終了します。`WRDE_REUSE`での前回の呼び出しの結果は、新しい展開が完了するまで利用可能なままです。[ゲストのチェック](tests/pthread-cancel-wordexp.c)

ゲストの`/bin/sh`がイメージにインストールされている必要があります。libcはソーステキストを別個の引数として渡します。シェルは置換を実行する前にリスト全体を検査し、その後`for`ループと同じ単語解析を使用します。シェルの制限が適用されます: 128単語と4096バイトの結果テキスト、および`ARG_MAX`です。[libcアダプタ](src/ffi/wordexp.rs) · [ゲストのチェック](tests/wordexp.c) · [POSIX wordexp](https://pubs.opengroup.org/onlinepubs/9799919799/functions/wordexp.html)

<a id="базы-ключзначение-ndbm"></a>

<a id="ndbm-keyvalue-databases"></a>

### ndbmキー–値データベース

Cでは、`<ndbm.h>`をインクルードし、`dbm_open(path, O_CREAT | O_RDWR, 0600)`経由でデータベースを作成し、キーと値をポインタと長さの組`datum`として渡します。`dbm_store`はエントリを挿入または置換し、`dbm_fetch`は値を返し、`dbm_firstkey`と`dbm_nextkey`はキーを反復します。キーと値はゼロバイトを含むことができます。結果ポインタは、このファイルディスクリプタでの結果を伴う次の操作まで借用されます。キーと値の合計サイズの最大は4096バイトです。

データベースは、独自の DCPU-32 形式の単一の `path.db` ファイルに保存されます。新しいエントリは末尾に追加されます。再度開くとき、不完全な最後のレコードは無視され、書き込み用に開くとその末尾が削除されます。ファイルサイズは更新と削除で増加します。複数プロセスによる共有書き込みでは、アプリケーションがデータベースのオープンと更新を同期する必要があります。ファイルはプロセス名前空間内の通常の POSIX 呼び出しで開かれます。[libc adapter](src/ffi/ndbm.rs) · [Record format](src/ndbm.rs) · [Guest check](tests/ndbm.c) · [POSIX ndbm](https://pubs.opengroup.org/onlinepubs/9799919799/functions/dbm_open.html)

<a id="учёт-сеансов-utmpx"></a>

<a id="utmpx-session-accounting"></a>

### utmpxセッション会計

有効UID 0 は [<utmpx.h>](include/utmpx.h) から `pututxline()` を介してイベントを発行できる。`getutxent()` はレコードを順番に読み取り、`getutxid()` は現在位置からイベント種別またはプロセス識別子で検索し、`getutxline()` は端末名でレコード `LOGIN_PROCESS` と `USER_PROCESS` を検索する。データベース全体を検索するには、まず `setutxent()` を呼び出す。レコードはイベントを登録したプログラムによって発行される。返されたポインタは次の結果まで有効である。

現在のデータベースは`/tmp/.dcpu32-accounting/utmpx`にあります。最初の書き込み時に、ディレクトリはrootによって作成され、アクセスモードは`umask`を考慮します。ディレクトリとファイルは所有者、型、パーミッションによって検査され、オープン時にシンボリックリンクは禁止されます。POSIXロックがプロセスを調整します。既存のレコードを更新する場合、新しいバージョンは別途書き込まれ、書き込みの成功後に可視になります。[データベースアクセス](src/utmpx/database.rs) · [libcアダプタ](src/ffi/utmpx.rs) · [レコード形式](src/utmpx.rs) · [ゲストのチェック](tests/utmpx.c) · [POSIX utmpx](https://pubs.opengroup.org/onlinepubs/9799919799/functions/pututxline.html)

<a id="каталоги-сообщений"></a>

<a id="message-catalogs"></a>

### メッセージカタログ

ゲストでコマンド`gencat /tmp/app.cat /app.msg`を使ってカタログをビルドし、`<nl_types.h>`を接続します。GNU gencatカタログもサポートされます。`catopen("/tmp/app.cat", NL_CAT_LOCALE)`経由でファイルを開き、`catgets(catalog, NL_SETD, id, "default")`経由で文字列を取得し、`catclose`経由で閉じます。カタログは通常のファイルサービスを通じて読み取られます。文字列はカタログが閉じられるまで利用可能なままです。[コマンドとソース形式](../programs/README.ja.md) · [生成から読み取りまでのゲストのチェック](../tests/gencat.py)

`/` を含む名前はパスとして開かれる。単純な名前の場合、検索は `NLSPATH` を考慮し、次にフォールバック `C` で `/usr/share/locale/<locale>/LC_MESSAGES` を確認する。フラグ `NL_CAT_LOCALE` は現在のカテゴリ `LC_MESSAGES` を選択し、フラグ `0` は `LANG` を選択する。[ヘッダー](include/nl_types.h) · [ゲストチェック](tests/catgets.c)

<a id="системный-журнал"></a>

<a id="system-log"></a>

### システムログ

C では `<syslog.h>` をインクルードし、`syslog(LOG_NOTICE, "задача %d завершилась", number)` を呼び出します。システムログは POSIX サービスと 9P デバイスエクスポートを介してコンソールを使用します。レコードには優先度、UTC 時刻、タグ、および `LOG_PID` がある場合はプロセス番号が含まれます。`%m` は呼び出し時にメッセージを `errno` に置き換えます。`setlogmask` はプロセス全体のメッセージをフィルタリングします。送信は POSIX サービス接続を使用するため、`openlog` と `closelog` は設定で動作し、アプリケーションのファイルディスクリプタを割り当てません。

1 行には終端の改行を含めて最大 1024 バイトが含まれます。印刷可能な ASCII 以外のバイトは `\xNN` として送信されます。レコードは永続ストレージなしでコンソールに出力されます。[ヘッダー](include/syslog.h) · [ゲストチェック](tests/syslog.c)

<a id="случайные-байты"></a>

<a id="random-bytes"></a>

### ランダムバイト

暗号学的初期状態には、`<unistd.h>` から `getentropy(buffer, length)` を呼び出す。単一リクエストの上限は `<limits.h>` から `GETENTROPY_MAX` によって設定され、256 バイトに等しい。POSIX サービスは信頼された 9P デバイスエクスポートを読み取り、完全な読み取りの後にのみ結果をバッファにコピーする。同じソースは読み取り用に `/dev/urandom` を介して利用できる。ソースが失敗した場合、`getentropy` は `ENOSYS` とともに `-1` を返す。[ゲストチェック](tests/getentropy.c)

<a id="поиск-учётной-записи"></a>

<a id="account-lookup"></a>

### アカウント検索

`getpwnam` と `getpwuid` はプロセス名前空間を介してゲストの `/etc/passwd` を読み取ります。レコードには名前、パスワードフィールド、UID、GID、GECOS、ホームディレクトリ、シェルが含まれます。有効な識別子を持つ最初の一致レコードが返されます。ファイルまたはレコードが存在しない場合は空の結果になります。アクセスエラーと読み取りエラーは呼び出し元に返されます。同じストリーミングパーサがユーティリティとシェルで使用されます。シェルの標準ディスクにはユーザーおよびグループのレコード `root` が含まれます。[ソースファイル](../rootfs/etc) · [Rust パーサ](src/accounts.rs) · [POSIX getpwnam](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getpwnam.html)

Rust では、`dcpu32_user::accounts`の関数は呼び出し元のバッファからの文字列を含むレコードを返します。C では、変種`getpwnam_r`と`getpwuid_r`は呼び出し元の構造体とバッファを埋め、エラーコードを直接返します。レコードが存在しない場合、それらは0を返し、`NULL`を`result`に書き込みます。`ERANGE`では、バッファを拡大して呼び出しを繰り返します。`_r`を伴わない変種は、次の検索で置き換えられる可能性があるライブラリメモリへのポインタを返します。[C ヘッダ](include/pwd.h) · [ゲスト ABI チェック](tests/passwd.s)

C 関数 `getpwent` と `getgrent` はプロセス名前空間を介して同じデータベースを順次読み取ります。`setpwent` と `setgrent` は反復を再開し、`endpwent` と `endgrent` は対応するファイルディスクリプタを閉じます。データベースの終端では、`errno` を保持したまま NULL が返されます。結果は名前または ID による検索と同じライブラリメモリを使用します。[データベースカーソル](src/accounts/database.rs) · [C ABI チェック](tests/check-c-abi.sh) · [POSIX getpwent](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getpwent.html) · [POSIX getgrent](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getgrent.html)

`getgrnam` と `getgrgid` は、名前または GID によってゲスト `/etc/group` 内のグループを検索する。Rust メソッド `Group::members()` は呼び出し元のバッファからの名前を反復処理する。C では、バリアント `getgrnam_r` と `getgrgid_r` は、空のリストの場合も含め、終端 `NULL` を持つ整列配列 `gr_mem` もそこに格納する。エラー、レコードの欠落、メモリの寿命は、ユーザー検索の場合と同じ方法で処理される。[C ヘッダー](include/grp.h) · [ゲスト ABI チェック](tests/group.s) · [POSIX getgrnam](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getgrnam.html)

<a id="форматированные-диагностики"></a>

<a id="formatted-diagnostics"></a>

## フォーマット済み診断

`<fmtmsg.h>` からの `fmtmsg` は、標準の重大度レベルで診断を出力する。`MM_PRINT` はストリーム `stderr` に書き込み、`MSGVERB` によってそのコンポーネントを選択する。`MM_CONSOLE` はファイルサービスを介して完全なメッセージを `/dev/console` に出力する。レコードが2つの宛先のうち1つでのみ成功した場合、呼び出しはどの宛先が利用できないかを報告する。[ゲストチェック](tests/fmtmsg.c)

<a id="именованные-очереди-posix"></a>

<a id="posix-named-queues"></a>

## POSIX 名前付きキュー

[キュードメイン](src/named_message_queue.rs) はオープン記述、メッセージ、通知をサービスします。最高優先度の最も古いメッセージが最初に配信されます。受信バッファはそのキューに設定された最大メッセージサイズを収容できなければなりません。`O_NONBLOCK` への変更は継承されたオープン記述を介して可視になります。名前が削除された後、キューは最後の記述が閉じられるまで存続します。

ドメインは 8 つのキュー、キューあたり最大 16 メッセージ、合計 32 メッセージをサポートします。作成時に、指定された容量のための空間が予約されます。優先度は 0 から 31 の範囲です。デフォルトでは、キューはそれぞれ最大 1024 バイトの 4 つのメッセージを保持します。通知はワンショットであり、新しいメッセージがすでに待機しているリーダーを見つけた場合に保持されます。

[Rust API](src/mqueue.rs) と [`<mqueue.h>`](include/mqueue.h) は `mq_open`、`mq_close`、`mq_unlink`、`mq_getattr`、`mq_setattr`、`mq_send`、`mq_receive` を提供します。名前 `/jobs` とフラグ `O_CREAT | O_RDWR` でキューを作成します。名前の書き込みは [9P エクスポート `mqueue`](../9p.ja.md#изменяемый-экспорт-в-ram) を介して行われ、ブロックされた送信者とリーダーはマイクロカーネルを介して待機します。[ゲストチェック](src/bin/probes/named_queues.rs) はダイレクトプロファイルと 9P プロファイルで実行されます。`mq_timedsend` と `mq_timedreceive` は、操作が待機しなければならない場合、`CLOCK_REALTIME` に基づく絶対期限を使用します。期限が切れると、呼び出しは `ETIMEDOUT` を返します。`O_NONBLOCK` では、利用できない操作は直ちに `EAGAIN` を返します。`mq_notify` は `SIGEV_SIGNAL`、`SIGEV_NONE`、登録解除をサポートします。キューごとに 1 つのプロセスのみがイベントに登録できます。空のキューから非空への遷移時に、サービスはすでに待機しているリーダーにメッセージを配信します。リーダーのリクエストがキャンセルされ、メッセージがキューに残っている場合、サービスはコード `SI_MESGQ`、値 `sigval`、PID、送信者の実 UID を持つ通知を配信します。シグナルのための空間は登録時に予約されます。上限が使い果たされると、呼び出しは `EAGAIN` を返します。[POSIX mq_receive](https://pubs.opengroup.org/onlinepubs/9799919799/functions/mq_receive.html) · [POSIX mq_notify](https://pubs.opengroup.org/onlinepubs/9799919799/functions/mq_notify.html)

`mq_notify(SIGEV_THREAD)` は、渡された `sigev_value` を伴って別のデタッチされたスレッドで `sigev_notify_function` を呼び出す。C では、属性は `sigev_notify_attributes` によって設定される。Rust では、`mqueue::mq_notify_thread` を使用する。スレッドは登録時に予約され、マイクロカーネル IPC を介して POSIX サービスからのワンショット応答を待つ。配信は、キューが空から非空への同じ遷移を使用する。登録解除、登録されたディスクリプタのクローズ、`exec`、およびプロセス終了は待機を解放する。[ゲストチェック](tests/pthread-mq-notify.c)

<a id="очереди-сообщений-system-v"></a>

<a id="system-v-message-queues"></a>

## System V メッセージキュー

[Rust API](src/sysv_message.rs) と [`<sys/msg.h>`](include/sys/msg.h) はゲストプログラムに System V キューを提供します。`msgget(IPC_PRIVATE, 0600)` から始めます。`msgsnd` は正の型を持つ本文を送信し、`msgrcv` は型によってメッセージを選択し、`msgctl` は情報を読み取り (`IPC_STAT`)、所有者、モード、クォータを変更し (`IPC_SET`)、またはキューを削除します (`IPC_RMID`)。共有キーには、9P 名前空間内のパスを伴う `ftok` を使用します。

ユーザー POSIX サービスは 8 つのキューと、空のものを含めて合計最大 16 メッセージを格納します。1 つの本文は最大 4088 バイトを保持し、初期キュー割り当て量は 16 KiB です。ブロッキング操作はマイクロカーネル IPC を介して待機します。捕捉されたシグナルは `EINTR` で待機を中断し、キューの削除は `EIDRM` で待機者を終了させます。

呼び出しパスは [IPC アダプタ](src/server/message_queues.rs) を通って [キュードメイン](src/message_queue.rs) に入ります。負の型では、`MessageQueues::receive` は一致する最も低い型を持つ最初のメッセージを取得します。コピーが失敗した場合、メッセージはキューに残ります。`make -C os check` は両方のプロファイルで [ゲストチェック](src/bin/probes/message_queues.rs) を実行します。[POSIX msgrcv](https://pubs.opengroup.org/onlinepubs/9799919799/functions/msgrcv.html)

<a id="наборы-семафоров-system-v"></a>

<a id="system-v-semaphore-sets"></a>

## System V セマフォセット

[Rust API](src/sysv_semaphore.rs) と [`<sys/sem.h>`](include/sys/sem.h) は `semget`、`semop`、および操作 `semctl` を提供します。試行には、`semget(IPC_PRIVATE, 1, 0600)` を介してセットを作成し、`semop` を使用して 0 番目のセマフォを 1 増やします。共有キーには、9P 名前空間内のパスを伴う `ftok` を使用します。

C プログラムでは、`union semun { int val; struct semid_ds *buf; unsigned short *array; };` を宣言する。`SETVAL` には `val` を、`IPC_STAT` には `buf` を、`GETALL` と `SETALL` には `IPC_SET` または `array` を渡す。

[セットドメイン](src/semaphore_set.rs) は 8 つのセット、セットあたり最大 16 セマフォ、配列内で最大 32 操作をサポートします。操作は順番に実行され、まとめて公開されます。ブロック時には、最初の実行不可能な操作の待機のレコードが保持されます。`SEM_UNDO` は PID による調整を格納し、`SETVAL` と `SETALL` は対応する調整をクリアし、プロセスの終了は許容されるカウンタ範囲内で残りの調整を適用します。

[IPC アダプタ](src/server/semaphore_sets.rs)は待機の間、操作配列を保持します。捕捉されたシグナルは`semop`を`EINTR`で終了させるか、`SA_RESTART`で再開します。セットの削除は待機者を`EIDRM`で終了させます。[ゲスト側チェック](src/bin/probes/semaphore_sets.rs)は`make -C os check`の一部として両方のプロファイルで実行されます。[POSIX semop](https://pubs.opengroup.org/onlinepubs/9799919799/functions/semop.html) · [POSIX semctl](https://pubs.opengroup.org/onlinepubs/9799919799/functions/semctl.html)

<a id="общая-память-system-v"></a>

<a id="system-v-shared-memory"></a>

## System V 共有メモリ

[Rust API](src/sysv_shared_memory.rs) と [`<sys/shm.h>`](include/sys/shm.h) は `shmget`、`shmat`、`shmdt`、`shmctl` を提供します。初回実行には、`shmget(IPC_PRIVATE, 4096, 0600)` を介してセグメントを作成し、`shmat(id, NULL, 0)` を介してそれをアタッチします。共有キーには、9P 名前空間内のパスを伴う `ftok` を使用します。

[セグメントドメイン](src/shared_memory.rs) はキー、パーミッション、タイムスタンプ、PID によるアタッチメントを格納します。`IPC_RMID` はキーを直ちに解放しますが、メモリは最後のデタッチまで以前のアタッチメントからアクセス可能なままです。同じキーを持つ新しいセグメントは新しい識別子を取得します。プロファイルはそれぞれ最大 1 MiB の 8 つのセグメントと、プロセスあたり 8 つのアタッチメントをサポートします。

[IPC アダプタ](src/server/shared_memory.rs) はマイクロカーネルに共有ページをマップさせます。`SHM_RND` はアドレスを `SHMLBA` に切り捨て、`SHM_RDONLY` は書き込みを禁止します。範囲がすでに占有されている場合、アタッチメントは拒否されます。デタッチはアタッチメントの初期アドレスと呼び出し `shmdt` を使用します。`fork` では、子はアタッチメントを継承します。成功した `exec` とプロセスの終了はそれらを削除しますが、`exec` の失敗時には以前のアタッチメントが残ります。[ゲストチェック](src/bin/shm-probe.rs) は `make -C os check` の一部として両方のプロファイルで実行されます。[POSIX shmat](https://pubs.opengroup.org/onlinepubs/9799919799/functions/shmat.html) · [POSIX shmctl](https://pubs.opengroup.org/onlinepubs/9799919799/functions/shmctl.html)

<a id="динамическая-загрузка"></a>

<a id="dynamic-loading"></a>

## 動的ロード

ゲスト Rust は `dcpu32_user::dynamic::Library` を介して DCPU-32 ELF32 ライブラリをロードする。`Library::open` は POSIX サービスを介してファイルを開き、標準プロファイルで 9P を介してそのデータを取得する。`Library::open_with` はさらに、インポート名を解決するための関数を受け入れる。それは各名前に対して一貫したアドレスを返さなければならず、インポートオブジェクトはライブラリがそれらにアクセスできる限り存続しなければならない。`Library::symbol` はエクスポートされたシンボルのアドレスを返す。アドレスはライブラリがロードされている間有効である。シンボルを呼び出すには、Rust コードはその正確なシグネチャと呼び出し規約を必要とする。

[ELF およびリロケーションのチェック](src/dynamic/elf.rs) はバイトで動作し、デバイスにアクセスしません。[マッピングアダプタ](src/dynamic/mapping.rs) はオブジェクトをプライベートページに配置し、リロケーションを適用し、マイクロカーネルを介して最終的なパーミッションを設定します。ロードの失敗は一時的なマッピングを解放します。Rust API は単一のオブジェクトをロードし、プロセスによって渡された検索を介してそのインポートを解決します。C API は 9P を介してグラフ全体 `DT_NEEDED` をロードします。スラッシュを含む依存名はパスとして使用され、単純な名前は `/lib` と `/usr/lib` で検索されます。エラー時には、現在の操作によって開かれたマッピングのみが削除されます。[ライブラリ形式](../../docs/abi.ja.md#51-разделяемый-объект)

C では、`<dlfcn.h>` をインクルードし、`dlopen("/libexample.so", RTLD_NOW | RTLD_LOCAL)` を呼び出します。`dlsym` を介してエクスポートを取得し、`dladdr` を介してアドレス情報を取得し、次に `dlclose` を介してファイルディスクリプタを閉じます。`dlerror` は現在のスレッドの最後のエラーを返してリセットします。両方のモード `RTLD_NOW` と `RTLD_LAZY` はロード時にリロケーションを実行します。ディレクトリのない名前は作業ディレクトリに対して解決されます。同じ inode を再度開くとマッピングが再利用されます。`RTLD_GLOBAL` は後続のロードのためにエクスポートを公開します。依存関係は、`DT_NEEDED` リンクまたは解決されたインポートを介してオープンなファイルディスクリプタから到達可能である間、マップされたままです。そのような最後のファイルディスクリプタが消えると、サイクルはアンロードされます。プロセスレジストリは同時に 32 ライブラリを保持します。

`dlopen(NULL, …)` は現在のプロセスの共有ルックアップスコープを開く。最初にメインプログラムのエクスポートされたシンボルが検索され、次にグローバルにロードされたライブラリのシンボルが検索される。同じ順序は、プラグインが同じ名前の定義を持っている場合でも、通常のシンボル可視性を持つプラグインのリロケーションにも適用される。`DT_SYMBOLIC` を持つライブラリと `STV_PROTECTED` を持つ定義は、独自のバインディングを保持する。特定のシンボルをエクスポートするには、例えば Rust `-C link-arg=--export-dynamic-symbol=NAME` を介して、`--export-dynamic-symbol=NAME` をリンカに渡す。`-E` はプログラムの適切なすべてのグローバル定義と弱定義をエクスポートする。`dladdr` はマップされたライブラリのアドレスを記述する。[プロセスレジストリ](src/dynamic/registry.rs) · [POSIX dlopen](https://pubs.opengroup.org/onlinepubs/9799919799/functions/dlopen.html)

Rustc は sysroot から `dcpu32-ld` を選択します。sysroot が `--export-dynamic-symbol` が現れる前にビルドされた場合、プロジェクトルートからインストールされたリンカを更新してください。

```sh
cargo build --locked --release -p dcpu32-rust --bin dcpu32-ld
host=$("$RUSTC" -vV | sed -n 's/^host: //p')
sysroot=$("$RUSTC" --print sysroot)
install -m 755 target/release/dcpu32-ld "$sysroot/lib/rustlib/$host/bin/dcpu32-ld"
```

`make -C os dynamic-loader-check` を実行します。[ゲストプログラム](src/bin/dynamic-loader-probe.rs) はアーカイブからライブラリをロードし、BSS とコードの書き込み保護をチェックし、インポートをメインプログラムのエクスポートに解決し、オブジェクトをアンロードします。[9P を介したエンドツーエンド実行](../tests/dynamic-loader.py)

<a id="создание-процесса-и-ожидание"></a>

<a id="process-creation-and-waiting"></a>

## プロセスの作成と待機

`fork()` は新しいプロセスの PID を親に返し、子にはゼロを返します。カーネルはプロセスページをコピーし、サーバーは別のファイルディスクリプタテーブルを作成します。オープンなファイルへの継承された参照はその位置を共有します。あるプロセスでファイルディスクリプタを閉じても、他のプロセスの参照は保持されます。子での未完了のファイル名転送は最初からやり直されます。[Rust の例](src/bin/fork-probe.rs)

`<pthread.h>` からの `pthread_atfork(prepare, parent, child)` はプロセス生成ハンドラを登録する。C および Rust の `fork()` は、登録の逆順で `prepare` を呼び出す。次に各プロセスは、自身の `parent` または `child` ハンドラを順方向に呼び出す。生成エラー時には親ハンドラが実行され、C 呼び出しは元のエラーを `errno` で返す。ヌルポインタは対応するハンドラをスキップする。

C では、`<signal.h>` の関数 `pthread_sigmask()` は呼び出しスレッドのマスクを変更するか、`set == NULL` のときにそれを読み取ります。エラーコードは直接返され、値 `errno` は保持されます。

C では、関数 `pthread_self()` は型 `pthread_t` の現在のスレッドの識別子を返します。同じプロセスの生存スレッドの識別子を `pthread_equal(a, b)` を介して比較します。Rust では、`pthread::thread_self()` を使用します。

C では、呼び出し `pthread_create(&thread, NULL, start, arg)` は 64 KiB のスタックとガードページを持つ結合可能なスレッドを作成します。スタックサイズは `pthread_attr_setstacksize` を介して、ガード領域サイズは `pthread_attr_setguardsize` を介して設定します。ゼロはガード領域を無効にします。Libc はそれを完全なページに切り上げ、`pthread_attr_getguardsize` は元の値を返します。最小スタックサイズは 16 KiB (`PTHREAD_STACK_MIN`) です。libc によって割り当てられた範囲全体は、ガードと起動データを含めて 255 ページ内に収まらなければなりません。マイクロカーネルはスレッドの終了時にこのマッピングを解放します。

`pthread_attr_setstack` は、読み書きに利用可能なアプリケーション範囲の下限アドレスとサイズを取得します。両方の境界は 16 バイトに整列されている必要があります。`pthread_attr_getstack` は指定された範囲を返します。アプリケーションはこのスタックの保護と解放に責任を持ち、`pthread_join` の後に再利用できます。属性を初期化するには `pthread_attr_init` を、モード `PTHREAD_CREATE_DETACHED` を選択するには `pthread_attr_setdetachstate` を使用します。`pthread_attr_t` を使用するゲスト C プログラムは、構造体の変更後に再ビルドする必要があります。[Guest check](tests/pthread-stack.c)

`pthread_rwlock_t` は複数の読み手または単一の書き手を許可します。ロックが保持されているとき、待機中のスレッドはマイクロカーネルの待機キューを使用します。最後の読み手または書き手が解放時に待機者を起床させます。書き手が待機している間も、読み手はアクティブな読み手に加わることができます。変種 `timed*` は `CLOCK_REALTIME` を使用し、変種 `clock*` は `CLOCK_MONOTONIC` も受け付けます。`PTHREAD_PROCESS_SHARED` では、オブジェクトを共有メモリに配置します。[ロック状態](src/pthread/rwlock.rs) · [ゲストチェック](tests/pthread-rwlock.c)

ヘッダー `<threads.h>` は ISO C のスレッド、ミューテックス、条件、一度限りの初期化、および `tss_*` キーを提供します。開始関数 `thrd_create` は符号付き `int` を返し、それを `thrd_join` が受け取ります。実装は pthread と同じマイクロカーネルのスケジューラと待機キューを使用します。`tss_*` キーはスレッドごとの値を格納し、終了時に登録されたデストラクタを呼び出します。`thread_local` 宣言はコンパイラとリンカにおける TLS 再配置サポートを必要としますが、これはまだ利用できません。[C ABI](src/ffi/threads.rs) · [ゲストチェック](tests/pthread-c11.c)

`pthread_getcpuclockid` は現在のプロセスのライブスレッドクロックを返します。`CLOCK_THREAD_CPUTIME_ID` は呼び出し元のスレッドを選択します。`clock_gettime` と `clock_getres` は 1 マイクロ秒の分解能を使用します。マイクロカーネルはスレッドの実行と、その要求に対するサーバの作業を計上します。`_POSIX_THREAD_CPUTIME` と `sysconf(_SC_THREAD_CPUTIME)` はバージョン `202405` を報告します。現在のスレッドのクロックに対する `clock_nanosleep` は、両方の種類の識別子に対して `EINVAL` を返します。スレッドが終了した後、そのクロック識別子は有効でなくなります。`timer_create` は両方の種類のスレッドクロック識別子を受け付けます。タイマーはプロセスに属し、そのクロックを計測するスレッドが終了すると解除されます。その後、タイマーは状態の照会と削除のために利用可能なままであり、再起動の試みは `EINVAL` を返します。[ゲストチェック](tests/pthread-cpu-clock.c)

`<sched.h>` と pthread はシステムの競合（`PTHREAD_SCOPE_SYSTEM`）をサポートし、通常ポリシー `SCHED_OTHER` は優先度 0、リアルタイムポリシー `SCHED_FIFO` と `SCHED_RR` は優先度 1–32 を持ちます。リアルタイムポリシーの割り当てには実効 UID 0 が必要です。PID を指定した呼び出しはプロセスの初期スレッドを対象とし、TID を指定した場合は特定のスレッドを対象とします。`nice` は `SCHED_OTHER` のクォンタムを制御し、`SCHED_RR` ではクォンタムは 10 ms です。スレッド `SCHED_FIFO` は `sched_yield` 上で同等の優先度に譲るか、ブロック時に譲ります。同期 IPC は、POSIX サービスとそれを提供する 9P バックエンドの優先度を、待機中のクライアントの優先度まで一時的に引き上げます。この優先度は、例えばタイムアウト `poll` 時の遅延応答の処理にも適用されます。ヘッダー `<unistd.h>` と `sysconf` はプロセスとスレッドのスケジューリングについてバージョン `202405` を報告します。デフォルトでは、新しいスレッドはポリシーを継承し、`PTHREAD_EXPLICIT_SCHED` は属性からそれを選択します。`PTHREAD_SCOPE_PROCESS` のサポートはまだ利用できません。[Guest check](tests/pthread-scheduling.c)

`pthread_join(thread, &result)` は終了を待機し、スレッド関数が返したポインタを書き込みます。書き込みを省略するには `NULL` を渡します。`pthread_detach(thread)` はスレッドをデタッチ済みとしてマークします。ワーカースレッドの場合、カーネルは終了時にスロットを解放し、スレッドがすでに終了していれば直ちに解放します。初期スレッドのレコードは、プロセスが終了するまで PID を格納します。結果が指すアプリケーションメモリは、アプリケーションの裁量に委ねられたままです。両方の関数はエラーコードを直接返し、`errno` を保持します。

`pthread_exit(value)` は呼び出しスレッドを終了します。隣接するスレッドは、初期スレッドが終了した場合も含めて、`pthread_join` を介して `value` を取得できます。最後のスレッドが終了すると、ライブラリは `exit(0)` を呼び出します。`atexit` ハンドラが実行され、親は `waitpid` を介してゼロステータスを受け取ります。

マクロ `pthread_cleanup_push(routine, arg)` と `pthread_cleanup_pop(execute)` は、単一の C 字句スコープ内で対を形成します。`pop(0)` の呼び出しは最上位のハンドラを削除します。非ゼロの引数はさらにそれを呼び出します。明示的な `pthread_exit` では、ライブラリは現在のスレッドの残りのハンドラを、最後に登録されたものから最初のものへと呼び出します。

`pthread_spin_lock` はアトミック操作で空きロックを取得します。ロックが保持されているとき、スレッドは再試行する前にプロセッサをスケジューラに譲ります。`pthread_spin_trylock` は直ちに `EBUSY` を返します。`fork` の後にこれを使用するには、オブジェクトを共有メモリに配置し、初期化時に `PTHREAD_PROCESS_SHARED` を渡します。Rust では、`pthread::SpinLock` が利用可能です。

`pthread_barrier_init` は 1 から 2147483647 までの参加者数を受け付けます。各ラウンドで、`pthread_barrier_wait` は 1 人の参加者に `PTHREAD_BARRIER_SERIAL_THREAD` を、他の参加者に 0 を返します。プロセスを同期するには、属性で `PTHREAD_PROCESS_SHARED` を設定し、バリアを共有メモリに配置します。Rust では、同じ契約が `pthread::Barrier` によって提供され、`Ok(true)` はラウンドの 1 人の参加者によって受信されます。

`pthread_once(&control, initialize)` は初期化を一度だけ実行します。`static pthread_once_t control = PTHREAD_ONCE_INIT` を宣言します。このオブジェクトに対するすべての呼び出しは、結果が公開された後に戻ります。初期化子が `pthread_exit` を呼び出した場合、別のスレッドが再試行する可能性があります。`fork` 後の子プロセスでは、完了した初期化は保持され、呼び出し元スレッドの初期化が継続します。

`pthread_key_create` はプロセス全体のキーを割り当てます。各スレッドは `pthread_getspecific` と `pthread_setspecific` に対して独自の値を格納します。終了時、クリーンアップハンドラの後に、ライブラリはデストラクタを呼び出す前に値をゼロにします。デストラクタは値を再び設定できます。制限は `<limits.h>` 内の `PTHREAD_KEYS_MAX` と `PTHREAD_DESTRUCTOR_ITERATIONS` として、および `sysconf` を介して利用できます。削除はデストラクタを呼び出さずにスロットを解放します。同じスロットの次のキーは異なる世代を受け取ります。DCPU-32 では、削除されたキーにアクセスすると、`pthread_getspecific` から `NULL` が、または `pthread_setspecific` と `pthread_key_delete` から `EINVAL` が得られます。[Guest check](tests/pthread-keys.c)

`pthread_cancel` は自身のプロセス内のスレッドの遅延キャンセルを要求します。これは `pthread_testcancel`、`pthread_join`、条件変数とセマフォでの待機、`wait`、`waitpid`、`waitid`、`sleep`、`nanosleep`、`clock_nanosleep`、`thrd_sleep`、`sigwait`、`sigwaitinfo`、`sigtimedwait`、`sigsuspend`、および `pause` で機能します。すでにブロックされている呼び出しもキャンセルできます。キャンセル時、libc はクリーンアップハンドラを逆順に呼び出し、次にキーデストラクタを呼び出します。成功した `pthread_join` は出力パラメータに `PTHREAD_CANCELED` を書き込みます。待機者のキャンセルは、次の呼び出しのためにターゲットスレッドの結果または子プロセスのステータスを保持します。[ゲストスリープと待機チェック](tests/pthread-cancel-process.c)

新しいスレッドは遅延キャンセルで開始します。`PTHREAD_CANCEL_ASYNCHRONOUS` を選ぶと、システムコールを行わないループでも、マイクロカーネルがユーザーコードを再開するときに保留中の要求を処理します。ファイル操作がブロック中の場合は、クリーンアップハンドラーの実行前に POSIX サーバーとのキャンセル処理を完了します。キャンセルが無効な間は要求が保留されます。[ゲスト側チェック](tests/pthread-cancel.c) · [マイクロカーネル実装](../kernel/src/scheduler/cancellation.rs)

`pread`、`pwrite`、`preadv`、および `pwritev` は、要求を POSIX サービスに転送する前にスレッドの保留中のキャンセルをチェックします。キャンセルが有効で既に要求されている場合、関数は読み取りまたは書き込みの前に `PTHREAD_CANCELED` でスレッドを終了します。[ゲストチェック](tests/pthread-cancel-positioned.c)

Rust では、`pthread::create`、`pthread::thread_join`、および `pthread::thread_detach` を使用します。カスタムスタックの場合、その開始、長さ、C 開始関数、引数、およびデタッチフラグを `unsafe pthread::create_on_stack` に渡します。スタックはスレッドが終了するまで利用可能なままでなければなりません。低レベルの `pthread::start_on_stack` は、それ自体が `pthread::exit_worker` を呼び出すエントリポイントを受け取ります。

ワーカースレッドは、プロセスの別のスレッドによって開かれたファイルディスクリプタを介して通常のファイルを読み書きできます。`read` と `write` の後、両方のスレッドは同じ位置を認識します。呼び出し `pread` と `pwrite` はそれを保持します。

`pthread_mutex_*` は通常、エラーチェック、および再帰ミューテックスをサポートします。C では、`PTHREAD_MUTEX_INITIALIZER` または `pthread_mutex_init` を使用します。関数はエラーコードを直接返し、`errno` を保持します。Rust では、`pthread::Mutex` と `pthread::MutexAttr` が利用可能です。`PTHREAD_PROCESS_SHARED` では、オブジェクトを書き込み可能な `MAP_SHARED` マッピングに配置します。ゲストテストは、9P エクスポートを介して POSIX 共有メモリ内にそれを作成し、同じワードの異なる仮想アドレスを使用するプロセスをブロックします。

競合のない通常のミューテックスは、CAS を介して取得および解放されます。競合時、マイクロカーネルはブロックする前にワードの状態をチェックし、解放時には単一のトラップでワードをクリアして待機者を起床させます。`pthread_mutex_timedlock` は `CLOCK_REALTIME` ごとの絶対期限を受け付け、`pthread_mutex_clocklock` は `CLOCK_MONOTONIC` も受け付けます。ロバストミューテックスは、ロックを保持していたスレッドの終了後、次の所有者に `EOWNERDEAD` を返します。[Rust ミューテックス](src/pthread.rs) · [ゲストテスト](src/bin/probes/pthread_mutex.rs)

`PTHREAD_PRIO_NONE` はデフォルトのミューテックスプロトコルです。`PTHREAD_PRIO_INHERIT` では、待機中のスレッドは待機チェーンに沿う場合も含めて、自身の優先度をミューテックスの所有者に渡します。マイクロカーネルは基本優先度を別途計上します。共有メモリ内のミューテックスの場合、所有者のところで同じ物理ワードのマッピングをチェックします。プロトコルは通常およびロバストミューテックスに適用されます。`PTHREAD_PRIO_PROTECT` は所有者の実効優先度を、保持しているミューテックスの最高の上限まで引き上げます。上限は `pthread_mutexattr_setprioceiling` を介して設定するか、ロックを保持している間に `pthread_mutex_setprioceiling` を介して変更します。範囲は `SCHED_FIFO` と一致し、デフォルト値は 1 です。基本優先度を超えて引き上げるには実効 UID 0 が必要です。条件変数で待機する場合、上限はミューテックスの解放とともに解除され、再取得時に適用されます。[ゲスト C ABI チェック](tests/pthread-mutex-protocol.c)

条件変数は、C では `pthread_cond_*` を介して、Rust では `pthread::Condvar` を介して利用可能です。アプリケーションはミューテックスの下でループ内で条件をチェックします。待機はミューテックスを解放し、単一のトラップで登録します。起床、プロセスシグナル、またはタイムアウトの後に戻る前に、ライブラリはミューテックスを再取得します。深さが 1 より大きい再帰ミューテックスは保持されたままです。`signal` は 1 人の待機者を起床させ、`broadcast` はすべてを起床させます。

`pthread_condattr_setclock` は `pthread_cond_timedwait` に対して `CLOCK_REALTIME` または `CLOCK_MONOTONIC` を選択します。`pthread_cond_clockwait` はクロックを明示的に受け取ります。モード `PTHREAD_PROCESS_SHARED` は書き込み可能な `MAP_SHARED` で動作します。待機がキャンセルされると、libc はミューテックスを再取得し、その後でのみクリーンアップハンドラを実行します。マイクロカーネルはキャンセルされたスレッドをキューから削除するため、次の `pthread_cond_signal` が別の待機者を起床できます。[Rust condition variables](src/pthread/condition.rs) · [Shared memory test](src/bin/probes/pthread_condition.rs) · [Cancellation test](tests/pthread-cancel-waits.c)

`_POSIX_THREAD_PROCESS_SHARED` と `sysconf(_SC_THREAD_PROCESS_SHARED)` は `202405` を返します。2 つのプロセスは同じ `shm_open` オブジェクトを開き、異なる仮想アドレスにマップし、その中に配置されたミューテックスと条件変数を介して同期できます。9P プロファイルでは、名前はファイルサービスによって解決され、待機と起床はマイクロカーネルによって共有ページに結び付けられます。[C ABI チェック](tests/sysconf-options.c)

`<unistd.h>` の `_Fork()` はハンドラを呼び出さずにプロセスを作成し、シグナルハンドラから利用できます。Rust ではこれは `fork_without_handlers()` に対応します。`posix_spawn()` もこの経路を使用します。この呼び出しはワーカースレッドから利用できます。子プロセスでは呼び出しスレッドのコピーのみが実行され、オープン記述子、名前付きキュー、System V セグメントはプロセスから継承されます。[Implementation](src/atfork.rs) · [Guest check](src/bin/fork-probe.rs) · [POSIX fork](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fork.html)

Rust の呼び出し `waitpid(pid, options)` は PID とエンコードされたステータスの組を返します。正の PID は特定の子を選択し、`-1` は任意の子を選択し、0 は呼び出し元プロセスのグループから子を選択し、`-1` より小さい値は `-pid` 番のグループから子を選択します。一致する子がまだ実行中の場合、`WNOHANG` は `(0, 0)` を返します。一致する子がない場合、呼び出しは `ECHILD` を返します。C では、`waitpid(pid, &status, options)` または `wait(&status)` と `<sys/wait.h>` のマクロを使用します。0 の結果およびエラー時には、変数 `status` は以前の値を保持します。

Rust では、呼び出し `waitid(idtype, id, options)` は PID、実 UID、イベントコード、およびステータスを含む `Ok(Some(WaitInfo))` を返します。C では、呼び出し `waitid(P_PID, child, &info, WEXITED | WNOWAIT)` は 0 を返し、`siginfo_t` を埋めます。`P_PID` は子を選択し、`P_PGID` はグループを選択し、`P_ALL` はすべての子を選択します。`WEXITED`、`WSTOPPED`、および `WCONTINUED` から少なくとも 1 つのイベントを指定します。`CLD_EXITED` では、`si_status` フィールドに完全な 32 ビットの終了コードが含まれます。他のイベントでは、シグナル番号が含まれます。`WNOWAIT` では、イベントは次の `waitid` または `waitpid` のために利用可能なままです。一致する子が存在するが所望のイベントがまだ利用できない場合、`WNOHANG` は Rust では `Ok(None)` を返し、C では `si_pid` と `si_signo` をゼロにします。[POSIX waitid](https://pubs.opengroup.org/onlinepubs/9799919799/functions/waitid.html) · [ゲストチェック](src/bin/fork-probe.rs)

<a id="группы-процессов-и-сеансы"></a>

<a id="process-groups-and-sessions"></a>

### プロセスグループとセッション

ブートアプリケーションはセッションおよびグループ 1 で開始します。`getppid` は親の PID を返すか、親を持たないプロセスの場合は 0 を返します。`getpgrp()` は現在のプロセスの PGID を返します。`getpgid(pid)` と `getsid(pid)` は指定されたプロセスのグループとセッションを照会します。PID が 0 の場合は現在のプロセスを選択します。

`setpgid(pid, pgid)` は現在のプロセスまたは同じセッション内のその子のグループを変更します。例えば、`setpgid(child, 0)` は子の PID を持つグループを作成します。親は、子の `execve` または `fexecve` が成功する前にのみこの関数を呼び出すことができます。`setsid()` は、呼び出し元プロセスの PID がグループ番号として空いている場合、その PID を持つセッションとグループを作成します。`fork` はグループとセッションを継承し、新しいイメージの開始はそれらを保持します。制御端末とジョブ制御シグナルはまだ利用できません。[スケジューラポリシー](../kernel/src/scheduler/process.rs) · [ゲスト例](src/bin/fork-probe.rs) · [C ABI](include/unistd.h)

<a id="сетевой-порядок-байтов"></a>

<a id="network-byte-order"></a>

### ネットワークバイトオーダー

C では、ヘッダ `<arpa/inet.h>` は 16 ビットおよび 32 ビットの数値をネットワークバイトオーダーで書き込むための `htons` と `htonl`、および逆変換のための `ntohs` と `ntohl` を提供します。関数 `inet_pton` と `inet_ntop` は、プロセスメモリ内で IPv4 および IPv6 アドレスをテキストとネットワークバイトの間で変換します。レガシーアプリケーション向けに、`inet_addr` は 1 から 4 個のコンポーネントを 10 進数、8 進数、または 16 進数表記で受け付けます。たとえば、`127.1` は `127.0.0.1` を意味します。解析エラーとブロードキャストアドレスは同じ値を返します。`inet_ntoa` は 10 進数の IPv4 表記を共有バッファに返し、そのバッファは次の呼び出しで上書きされます。ポート付きのアドレスには `struct sockaddr_in` または `struct sockaddr_in6` を使用し、未知のファミリの `getsockname` の結果には `struct sockaddr_storage` を使用します。ゲストトランスポートはローカルソケット `AF_UNIX` をサポートします。

`<netdb.h>` では、名前、別名、または番号によるプロトコルの検索と、レコードの順次反復が利用可能です。例えば、標準イメージ内の `getprotobyname("tcp")->p_proto` は 6 に等しくなります。結果を参照解除する前に、アプリケーションはそれが NULL でないことをチェックします。レコードはプロセスの名前空間内の `/etc/protocols` から読み取られます。`setprotoent(1)` はディレクトリを巻き戻し、検索間でファイルディスクリプタを開いたままにし、`endprotoent()` はそれを閉じます。[ディレクトリ形式](../rootfs/etc/protocols) · [ゲストテスト](tests/protocol-db.c)

同じヘッダーは `getservbyname`、`getservbyport`、`getservent`、`setservent`、および `endservent` を提供します。これらはゲストファイル名前空間を介して `/etc/services` を読み取ります。例えば、標準イメージ内の `getservbyname("www", "tcp")` は HTTP レコードを返し、`ntohs(entry->s_port)` は 80 を与えます。ポートで検索する場合、`htons(port)` を渡します。プロトコルポインタが null の場合、任意のトランスポートを許可します。関数はサービス検索結果に共有ストレージを使用しますが、プロトコルデータベースは独自のカーソルと結果を持ちます。[サービスリファレンス](../rootfs/etc/services) · [ゲストテスト](tests/protocol-db.c)

`gai_strerror(code)` は `<netdb.h>` からの各コード `EAI_*` に対して不変のメッセージを返します。`EAI_SYSTEM` については、具体的な理由を保存された `errno` から見つけることができます。0 を含む未知のコードに対して、関数は文字列 `Unknown address lookup error` を返します。

`getnameinfo` は IPv4 または IPv6 アドレスをホスト名とサービス名に変換します。ホスト名はまず `/etc/hosts` で検索されます。レコードがない場合、リゾルバは `getaddrinfo()` と同じ DNS サーバーを通じて PTR を要求します。IPv4 では `in-addr.arpa` が使用され、IPv6 では `ip6.arpa`、埋め込み IPv4 アドレスを持つ IPv6 では埋め込みアドレスのゾーンが使用されます。`NI_NUMERICHOST` はホスト名の検索をスキップします。サービス名はプロセス名前空間内の `/etc/services` から取得されます。TCP と UDP では、同じポートに異なる名前を割り当てることができます。レコードがない場合、関数は数値アドレスまたはポートを返し、`NI_NAMEREQD` を指定すると未知のホストに対して `EAI_NONAME` を返します。一時的な DNS 障害は `EAI_AGAIN` を返します。既知のローカルゾーンでは、`getnameinfo()` は `%eth0` を返し、`NI_NUMERICSCOPE` を指定すると `%1` を返します。`getaddrinfo()` はリンクローカルアドレスに対して両方の形式を受け付けます。各呼び出しは独立してディレクトリを読み取り、列挙位置 `getservent` を保存します。[ゲストチェック](tests/nameinfo.c)

`getaddrinfo` は同じディレクトリを通じて前方検索を実行します。例えば、`getaddrinfo("localhost", "http", &hints, &list)` に `SOCK_STREAM` を指定するとポート 80 のアドレスが得られます。`AF_INET6` を指定すると、`AI_V4MAPPED` オプションにより IPv4 アドレスを返すことができ、`AI_ALL` を併用すると両方のファミリーが有効になります。リストは呼び出し側のコードに属し、`freeaddrinfo` で解放するか、切り離した末尾を解放します。`/etc/hosts` での検索後、リゾルバはプロセス名前空間を通じて現在の `/etc/resolv.conf` を読み取ります。宣言された順序で、数値 IPv4 または IPv6 アドレスを持つ最大 3 つの `nameserver` レコードを使用します。例えば、`nameserver fd77::1` はゲスト Ethernet の反対側にある IPv6 サーバーを選択します。標準プロファイルでは、`nameserver fe80::1%eth0` はローカルアドレス `fe80::2` から同じチャネル上の DNS サーバーに接続します。ゾーンはインターフェース名またはそのインデックスで指定でき、例えば `%1` です。A、AAAA、PTR クエリは選択されたサーバーのアドレスファミリーに従います。一時的なエラーでは、リゾルバは次のサーバーを試します。リゾルバはクエリ用にランダムな識別子と送信元 UDP ポートを選択します。切り詰められた UDP 応答に対しては、リゾルバは同じサーバーに TCP でクエリを繰り返します。`AI_ADDRCONFIG` はゲストネットワークサービスで利用可能なファミリーを考慮します。TCP 応答は 4096 バイトに制限され、各レコードタイプにつき最大 16 個のアドレスが保存されます。[ゲストチェック](tests/addrinfo.c)

`search` ディレクティブは最大 6 つのサフィックスを設定し、`domain` は 1 つを設定します。これらのディレクティブのうち最後のものが有効になります。デフォルトでは、1 つ以上のドットを含む名前はまず絶対名としてチェックされます。`options ndots:N` は 0 から 15 までとは異なるしきい値を設定します。末尾にドットがある名前にはサフィックスは追加されません。現在の名前にアドレスがない場合、リゾルバは次の名前をチェックし、一時的な障害は検索を停止します。

デフォルトでは、リゾルバは各試行に 750 ms を与え、検索全体に 3 秒を与えます。`options timeout:N` は試行ごとの時間を整数秒で設定します。正の値は 30 秒に制限されます。すべての名前バリアントとアドレスタイプに対する全体の制限は、3 秒と設定されたサーバーを 2 回巡回する時間のうち大きい方です。切り詰められた応答と TCP 再試行は同じ試行の期限を使用します。[ゲスト DNS チェック](../tests/network-dns.py)

ネットワークサービスが有効な場合、`<net/if.h>` の `if_nameindex()` はインデックス 1 を持つ `eth0` と終端レコードを返します。`if_nametoindex()` と `if_indextoname()` は同じデータを使用します。リストは `if_freenameindex()` を介して解放します。ネットワークサービスがない場合、終端レコードのみが利用可能です。未知のインターフェースの検索は `ENXIO` を報告します。Rust では、同じインターフェースは `socket::network_interface()` を返します。[Check with network](../net/examples/network-dns-probe.rs) · [Check without network](tests/host-identity.c)

IPv4 ネットワークディレクトリは `getnetent`、`getnetbyname`、`getnetbyaddr` を通じて利用可能です。`/etc/networks` では、各レコードに名前、1 から 4 個の 10 進オクテット、およびオプションのエイリアスが含まれます。`n_net` フィールドにはホストバイトオーダーのネットワーク番号が含まれ、例えば `172.16` は `0xac10` を与えます。アプリケーションはディレクトリへの次のアクセスの前に必要なフィールドをコピーし、複数スレッドからの呼び出しを同期します。`setnetent` は反復を再開し、`endnetent` はリソースを解放します。[ゲストチェック](tests/protocol-db.c)

`gethostent()` は正規名、エイリアス、およびネットワークバイトオーダーのアドレスを含む `/etc/hosts` レコードを順次返します。ファイルの終端では、関数は NULL を返します。`sethostent(1)` はディレクトリを巻き戻し、`FD_CLOEXEC` でディスクリプタを保持します。`endhostent()` の呼び出しはそれを閉じます。複数スレッドからの列挙では、アプリケーションはアクセスを同期し、次の呼び出しの前に必要なフィールドをコピーします。[ゲストチェック](tests/addrinfo.c)

`inet_ntoa` が呼び出されると、ネイティブ DCPU-32 ABI は `struct in_addr` のコピーのアドレスを渡します。プロジェクトが Clang の中間 ARM フロントエンドでビルドする C コードでは、ヘッダーは同じ IPv4 アドレスを単一の 32 ビットワードとして渡すエントリポイントを選択します。両方のエントリポイントは同じフォーマッタを使用します。[ABI ゲストテスト](tests/network-order.c)

<a id="потоковые-сокеты-ipv6"></a>

<a id="ipv6-stream-sockets"></a>

### IPv6 ストリームソケット

`socket(AF_INET6, SOCK_STREAM, IPPROTO_TCP)` を開くと、9P ネットワークサービスの `tcp6` エクスポート内にセッションが割り当てられます。クライアントは発信接続には `connect` を、着信接続には `bind`、`listen`、`accept4` を使用します。Rust では、これらのアドレスに対して `bind_ipv6`、`connect_ipv6`、`accept4_ipv6` が利用可能です。着信 EOF と `shutdown(SHUT_WR)` はストリームの対応する方向のみを閉じます。[TCP IPv6 ゲストチェック](../tests/network-tcp6.py)

`::` へのバインドは、`fd77::2` 上およびチャネルローカルの `fe80::2` 上で TCP 接続を受け付けます。受け付けた接続に対して、`getsockname` は宛先アドレスを報告し、`fe80::/64` アドレスに対してはローカル名とリモート名に `sin6_scope_id` 内のインデックス `eth0` が含まれます。隣接ノードへの発信接続には、`getaddrinfo("fe80::1%eth0", …)` からのアドレスを渡すことができます。

`AF_INET6` ストリームソケットでは、バインド前に `IPV6_V6ONLY=0` を設定できます。このモードで `::` にバインドすると、両方のファミリーに対してポートが予約されます。単一の `accept4` が共有キューからの接続を受け付け、IPv4 アドレスは `::ffff:a.b.c.d` として返されます。同じアドレスを `bind` と `connect` に渡すことができます。デフォルトでは、`IPV6_V6ONLY` は 1 に等しいです。

TCP リスナーを再起動するには、古いソケットと新しいソケットで `bind` の前に `SOL_SOCKET` レベルで `SO_REUSEADDR` を設定します。受け入れられた接続はこのオプションを継承します。古いリスナーが閉じられた後、以前の接続がまだ開いているか `TIME_WAIT` にある間、新しいリスナーがポートを引き継ぐことができます。重複するアドレスとポート上で同時に 2 つのリスナーを置くことは禁止されています。[ゲストチェックを再起動](../tests/network-accept.py)

ポート 0 を指定した `bind` の場合、および未バインドの TCP ソケットの `connect` または `listen` の場合、ネットワークサービスは範囲 49152–65535 内のランダムな位置から空きポートの検索を開始します。ディスクリプタが閉じられた後もまだアクティブな TCP バインディングを含め、アドレスが重複するポートをスキップします。アプリケーションは `getsockname` を介して割り当てられたポートを取得します。[発信 TCP チェック](../tests/network-connect.py)

短い TCP 書き込みの場合、`<netinet/tcp.h>` を有効にし、`setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &enabled, sizeof enabled)` を設定します。非ゼロ値は Nagle アルゴリズムを無効にし、ゼロはそれを復元します。現在の値は `getsockopt()` によって返されます。このオプションはディスクリプタの複製間で共有され、受け入れられた接続はリスナーの設定を継承します。Rust では、`dcpu32_user::socket::{getsockopt, setsockopt, TCP_NODELAY}` が使用されます。サービスは 9P を介して `tcp/N/nodelay` または `tcp6/N/nodelay` 内で 0 または 1 の 1 バイトを読み書きします。[イーサネット上の TCP チェック](../tests/network-tcp6.py)

TCP では、空の `send` と `sendmsg` が 9P 経由で書き込み状態をチェックします。まだ接続が確立されていないソケットでは `ENOTCONN` を返し、書き込み側が開いている接続ではゼロを返し、`shutdown(SHUT_WR)` または `shutdown(SHUT_RDWR)` の後では `EPIPE` を返します。`MSG_NOSIGNAL` フラグは `SIGPIPE` を抑制します。[ゲストチェック](../tests/network-connect.py)

リモート側からの FIN の後、`poll` は残りのデータと EOF を読み取る準備ができていることを報告します。ローカルの書き込み側が開いている間、ソケットはまだ `POLLOUT` を報告できます。両方向が閉じられると、ローカルの FIN が確認される前でも `POLLHUP` が利用可能です。この状態では、`POLLIN` によりデータを最後まで読み取り、EOF を取得できます。[ゲストチェック](../tests/network-tcp6.py)

確立された TCP 接続のリセットは、保留中のエラー `ECONNRESET` を生成します。それが取得されるまで、`poll` は `POLLHUP` とともに `POLLERR` を報告します。以前に受信したデータは引き続き利用可能です。エラーは最初の書き込み操作、データが尽きた後の読み取り、または `getsockopt(SOL_SOCKET, SO_ERROR)` によって取得されます。ディスクリプタの複製はこのエラーを共有します。POSIX サービスは `tcp/N/error` または `tcp6/N/error` を介してそれを読み取ります。単一の 9P リクエストはオフセットゼロから 4 バイトを読み取り、値をリセットします。`connect-result` は依然として接続試行の結果を保存します。[ゲストチェック](../tests/network-connect.py)

C では、`SOCK_STREAM` または `SOCK_SEQPACKET` に対する `sendto` の呼び出しは、渡されたアドレスに関係なく、接続されたピアにデータを送信します。`SOCK_STREAM` では、`recvfrom` の呼び出しは `recv` の規則に従ってストリームを読み取り、成功するとアドレス長をゼロに設定します。`NULL` では、アドレスの代わりに、両方の関数が直ちに `send` または `recv` を呼び出します。他の呼び出しは最初に `SO_TYPE` を要求します。[ゲストチェック](../tests/network-connect.py)

<a id="датаграммы-ipv6"></a>

<a id="ipv6-datagrams"></a>

### IPv6 データグラム

ゲストアプリケーションは `socket(AF_INET6, SOCK_DGRAM, IPPROTO_UDP)` を開き、`struct sockaddr_in6` を `bind`、`connect`、`sendto`、`sendmsg` に渡します。`recvfrom` と `recvmsg` は送信者のアドレスを返します。`getsockname` と `getpeername` はローカルアドレスとリモートアドレスを報告します。Rust では、`bind_ipv6`、`connect_ipv6`、`sendto_ipv6`、`recvfrom_ipv6` および I/O ベクター付きのそれらのバリアントが利用可能です。操作は [9P ネットワークサービスの `udp6` エクスポート](../README.ja.md#ipv6-в-сетевой-службе) を使用します。

デフォルトでは、`IPV6_V6ONLY` は 1 に等しいです。このモードでは、IPv4 と IPv6 の UDP ソケットは、`0.0.0.0` と `::` にバインドする場合を含め、同じポート番号を使用できます。UDP ソケット `AF_INET6` では、バインド前に `IPV6_V6ONLY=0` を設定できます。そのようなソケットを `::` にバインドすると、両方のファミリーでポートが予約されます。アドレス `::ffff:0.0.0.0` は IPv4 のみにポートを予約し、特定のアドレスはそのファミリーにバインドを制限します。IPv4 データグラムはアプリケーションから `::ffff:a.b.c.d` として見え、最大 1472 バイトを含むことができます。

null の `sin6_scope_id` はデフォルトインターフェースを選択します。インデックス `eth0` は同じインターフェースを明示的に選択し、未知のインデックスは `ENODEV` を返します。受信したリンクローカルアドレスに対して、libc は Ethernet インターフェースインデックスを返します。アドレスが返されるとき、`sin6_flowinfo` フィールドはゼロに設定されます。[C ABI と Rust API のゲストチェック](../tests/network-udp.py)

`255.255.255.255` またはサブネットブロードキャストアドレスに UDP を送信するには、`SOL_SOCKET` レベルで `SO_BROADCAST` を有効にします。ネットワークサービスは `connect` で、および毎回の送信時にオプションをチェックします。オプションが無効な場合、これらの操作は `EACCES` を返します。この規則は IPv4 マップドアドレスに適用されます。ディスクリプタの複製は単一のオプション値を使用します。[ゲストチェック](../tests/network-udp.py)

`SO_REUSEADDR` は、そのようなバインディングを持つすべてのソケットでオプションが有効であれば、重複する UDP バインディングを許可します。ユニキャストデータグラムには 1 つの受信者が存在します。サービスはまず接続されたピアアドレスとの一致を考慮し、次に正確なローカルアドレス、ソケットファミリーとパケットファミリーの一致、そして成功した `bind` の時刻を考慮します。条件が等しい場合、最後にバインドされたソケットがそれを受信します。ブロードキャストデータグラムは一致するすべてのキューに配信されます。[再バインドゲストチェック](../tests/network-udp.py)

ポート 0 を指定した `bind` の場合、または未バインドの UDP インターネットソケットに対する最初の操作 `connect` または `sendto` の場合、ネットワークサービスは範囲 49152–65535 内の空きポートを選択します。ゲストのエントロピーデバイスから取得したランダムな位置から検索を開始し、重複するバインディングによって占有されているポートをスキップします。割り当てられたポートは `getsockname` を介して利用可能であり、UDP ソケットがリモートアドレスから切断されても保持されます。[エフェメラルポート選択](https://www.rfc-editor.org/rfc/rfc6056.html#section-3.3.1)

IPv6 マルチキャストを受信するには、UDP ソケットをグループアドレス上のポートまたは `::` 上のポートにバインドします。C では、`<netinet/in.h>` から `struct ipv6_mreq` をレベル `IPPROTO_IPV6` およびオプション `IPV6_JOIN_GROUP` または `IPV6_LEAVE_GROUP` とともに `setsockopt` に渡します。Rust では、`join_ipv6_group` と `leave_ipv6_group` を使用します。インデックス 0 は `eth0` を選択します。ディスクリプタの複製はメンバーシップを共有し、ソケットへの最後の参照を閉じるとそのサブスクリプションが削除されます。`udp6/N/ctl` を介して、POSIX サービスはコマンド `join АДРЕС` と `leave АДРЕС` を 9P サーバーに渡します。サーバーはソケットごとに最大 4 つのグループを保存し、最後のメンバーが離れるまでイーサネットインターフェースをサブスクライブします。[マルチキャストゲストチェック](../tests/network-udp.py)

接続された UDP ソケットでは、`shutdown` は `udp/N/ctl` または `udp6/N/ctl` 経由で読み取り、書き込み、または両方向を閉じます。`SHUT_RD` はすでに受信したデータグラムのキューを保持し、新しいものの受信を停止します。キューが尽きた後、`recv` はゼロを返し、C 呼び出し `recvfrom` もアドレス長をゼロに設定します。必須の送信元アドレスを返す Rust ラッパーは、この場合 `ENOTCONN` を返します。`SHUT_WR` はエラー `EPIPE` でそれ以上の送信を禁止します。両方向が閉じられた後、`poll` は `POLLHUP` を報告します。ファイルディスクリプタの複製は状態を共有します。ピアが割り当てられていないソケットは、`shutdown` にエラー `ENOTCONN` で応答します。[ゲスト確認](../tests/network-udp.py)

<a id="ipv4-multicast"></a>

### IPv4 マルチキャスト

IPv4 マルチキャストを受信するには、UDP ソケット `AF_INET` をグループアドレス上のポートまたは `0.0.0.0` 上のポートにバインドします。C では、`<netinet/in.h>` から `struct ip_mreq` をレベル `IPPROTO_IP` およびオプション `IP_ADD_MEMBERSHIP` または `IP_DROP_MEMBERSHIP` とともに `setsockopt` に渡します。`imr_multiaddr` フィールドはグループを指定し、`imr_interface` はデフォルトインターフェースまたはゲスト `eth0` のアドレス (`10.77.0.2`) を選択するために `0.0.0.0` を指定します。Rust では、`join_ipv4_group` と `leave_ipv4_group` が利用可能です。

POSIX サービスは 9P 経由で `join группа интерфейс` または `leave группа интерфейс` を `udp/N/ctl` に書き込みます。`dup` 以降のディスクリプタは単一のソケットのメンバーシップを使用します。各受信ソケットは個別にグループに参加し、特定のメンバーシップを持つ最後のソケットを閉じるとインターフェースのサブスクリプションが削除されます。[Rust API](src/socket.rs) · [ゲストチェック](../tests/network-udp.py)

<a id="локальные-потоковые-сокеты"></a>

<a id="local-stream-sockets"></a>

### ローカルストリームソケット

`sockatmark(fd)` はローカルソケットに対して 0 を返します。そのキューには帯域外データマークがないためです。チェックは受信キューを保持します。別のタイプの開いているディスクリプタに対してはエラー `ENOTTY` が返され、無効なものに対しては `EBADF` が返されます。

`socketpair(AF_UNIX, SOCK_STREAM, 0)` は 2 つの接続されたディスクリプタを作成します。両方向は `read` と `write` を介してバイトを転送し、バッファリングされた IPC 呼び出しを含みます。`SOCK_NONBLOCK`、`SOCK_CLOEXEC`、`SOCK_CLOFORK` は作成時に設定されます。`dup` と `fork` はソケット端の状態を共有します。`shutdown(SHUT_WR)` は書き込みを停止し、もう一方の端はキューを最後まで読み取って EOF を受信します。`SHUT_RD` は読み取りを停止し、受信キューを解放します。準備状態は `poll` と `select` に反映され、`fstat` はソケットタイプを報告します。Rust API は `dcpu32_user::socket` にあり、C API は `<sys/socket.h>` にあります。[ゲスト例](src/bin/socketpair-probe.rs) · [POSIX socketpair](https://pubs.opengroup.org/onlinepubs/9799919799/functions/socketpair.html)

`send` と `recv` は同じバッファリングされた交換を使用します。`MSG_NOSIGNAL` はシグナルなしで `EPIPE` を返します。`MSG_PEEK` は利用可能なバイトをコピーし、それらをキューに保持します。`MSG_WAITALL` は IPC バッファ境界を越えて指定された長さまで読み取りを続け、EOF、中断、または非ブロッキング待機時に読み取った部分を返します。`MSG_PEEK | MSG_WAITALL` と組み合わせると、利用可能なバイトが返されます。サポートされていないフラグは `EOPNOTSUPP` を与えます。[POSIX send](https://pubs.opengroup.org/onlinepubs/9799919799/functions/send.html) · [POSIX recv](https://pubs.opengroup.org/onlinepubs/9799919799/functions/recv.html)

`sendmsg` と `recvmsg` は、接続されたストリームソケット上で 1–16 個のバッファのリストを介してデータを転送します。Rust では関数はバッファスライスを受け取り、C では `struct msghdr` が使用されます。マイクロカーネルはリストを検証し、`iovec` の順序でデータを転送します。部分的な結果とフラグ `MSG_PEEK`、`MSG_WAITALL`、`MSG_NOSIGNAL` がサポートされます。[ゲスト側チェック](src/bin/socketpair-probe.rs) · [POSIX sendmsg](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sendmsg.html) · [POSIX recvmsg](https://pubs.opengroup.org/onlinepubs/9799919799/functions/recvmsg.html)

`SCM_RIGHTS` には、Rust では `sendmsg_with_rights` と `recvmsg_with_rights` を、C では `SOL_SOCKET` と `SCM_RIGHTS` を伴う `msg_control` を使用します。少なくとも 1 バイトのデータとともに、最大 32 個のディスクリプタを送信できます。受信側は、オフセットやステータスフラグを含む元のオープン記述を共有する新しいディスクリプタ番号を取得します。`MSG_CMSG_CLOEXEC` と `MSG_CMSG_CLOFORK` は、呼び出しが戻る前に新しいディスクリプタのフラグを設定します。スペースが不十分な場合、または `RLIMIT_NOFILE` に達した場合、`MSG_CTRUNC` が返されます。`MSG_PEEK` は別個のディスクリプタを生成し、メッセージをキューに保持します。制御データバッファがない場合、通常の読み取りは転送された参照を解放します。`SCM_RIGHTS` を含むセクションの後のデータは、次の呼び出しで利用可能です。[C ABI](include/sys/socket.h) · [ゲストチェック](src/bin/probes/socket_rights.rs)

タイムアウト`SO_RCVTIMEO`と`SO_SNDTIMEO`は、Cでは`setsockopt`、Rustでは`setsockopt_timeval`を介して設定されます。`timeval`がゼロの場合、制限は解除され、非ゼロの値はゲストの単調クロックに従って間隔を設定します。パラメータは、`dup`と`fork`の後、1つのソケットのディスクリプタ間で共有されます。`accept`を介して取得されたソケットは、タイムアウトがゼロで開始されます。`SO_RCVTIMEO`は読み取りの待機を制限し、`accept`、`SO_SNDTIMEO`は書き込みとブロッキング`connect`を制限します。期間が満了したとき、操作がまだ何も転送していなければ`EAGAIN`が返されます。`MSG_WAITALL`は単一の期限を使用し、すでに読み取られたバイトを返します。インターセプトされたシグナルは、バイトがまだ転送されていなければ、`EINTR`でタイム付き呼び出しを終了します。`MSG_DONTWAIT`は、`O_NONBLOCK`の値を保持したまま、`send`、`recv`、`sendmsg`、または`recvmsg`への単一の呼び出しを非ブロッキングにします。[ゲストチェック](src/bin/probes/socket_timeouts.rs)

<a id="локальные-датаграммы"></a>

<a id="local-datagrams"></a>

### ローカルデータグラム

`AF_UNIX/SOCK_DGRAM`は`socketpair`と`/tmp`内の名前をサポートし、9Pプロファイルを含みます。`sendto`は宛先アドレスを受け付け、`recvfrom`は送信時に指定されていれば送信者の名前を返します。`connect`はデフォルトの受信者を選択し、受信をその送信者に制限します。`sendto`は別の受信者を指定できます。Cでは`AF_UNSPEC`、Rustでは`disconnect_datagram`を伴う`connect`がこのバインディングを削除します。[ゲスト例](src/bin/probes/unix_datagram.rs)

単一の読み取り操作は、ゼロサイズのデータグラムを含め、1つのデータグラムを受信します。バッファが小さい場合、`MSG_PEEK`がなければ末尾が破棄されます。`recvmsg`は`MSG_TRUNC`を介して切り捨てを報告し、入力時の同じフラグは元のデータグラム長を返します。`MSG_WAITALL`はメッセージ境界を保持します。サービスは最大16個のメッセージを、それぞれ最大3968バイトまで、ソケットあたり最大8個まで保存します。このプールはデータグラムと`SOCK_SEQPACKET`で共有されます。`poll`、タイムアウト、および`MSG_DONTWAIT`は、POSIXサービスの共有イベントループを使用します。[キュー](src/descriptors/packet.rs)

Cでは、宛先または送信元アドレスは`sendmsg`と`recvmsg`内の`msg_name`を介して利用できます。Rustでは、このために`sendmsg_to`と`recvmsg_from`が提供されています。各データグラムは、長さゼロのデータバッファを持つメッセージを含め、`SCM_RIGHTS`を介して最大32個のディスクリプタを転送できます。データの切り捨て（`MSG_TRUNC`）とディスクリプタの切り捨て（`MSG_CTRUNC`）は独立して報告されます。`MSG_PEEK`の後、メッセージはキューに残ります。ソケットを閉じること、受信者が変わったときにキューをクリアすること、および通常の受信は、残りの参照を解放します。[ゲストチェック](src/bin/probes/unix_datagram_rights.rs) · [C ABI](include/sys/socket.h)

<a id="именованные-соединения"></a>

<a id="named-connections"></a>

### 名前付き接続

名前付き接続は、呼び出し `socket(AF_UNIX, SOCK_STREAM, 0)`、`bind`、および `listen` によって作成されます。クライアントは `socket` と `connect` を呼び出し、サーバーは `accept` を介してファイルディスクリプタを取得します。Rust では、パスは `UnixAddress::new(b"/tmp/service.sock")` で指定されます。C では、`struct sockaddr_un` が `sun_path` 内の終端 NUL とともに使用されます。`getsockname` と `getpeername` はアドレスを返し、名前のない端点ではファミリのみが返されます。[ゲスト例](src/bin/probes/unix_socket.rs) · [Rust API](src/socket.rs) · [sys/un.h](include/sys/un.h)

`accept4`は、ディスクリプタが発行される前に、受け入れられたソケットに`SOCK_NONBLOCK`、`SOCK_CLOEXEC`、および`SOCK_CLOFORK`を設定します。接続を待つかどうかはリスナーモードによって決まります。不明なビットは、接続をキューに残したまま`EINVAL`を返します。Rustでは`dcpu32_user::socket::accept4(fd, flags)`を使用し、Cでは`<sys/socket.h>`から`accept4(fd, address, &length, flags)`を使用します。[POSIX accept](https://pubs.opengroup.org/onlinepubs/9799919799/functions/accept.html) · [ゲストチェック](src/bin/probes/unix_socket.rs)

`SOL_SOCKET`レベルでの`getsockopt`は、`SO_TYPE`に対して`SOCK_STREAM`を返し、`SO_ACCEPTCONN`に対して現在のリスナー状態を返します。`SO_SNDBUF`と`SO_RCVBUF`は、各方向の固定キュー容量4096バイトを報告します。オプションはRustとCで読み取り可能です。[POSIX getsockopt](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getsockopt.html)

`bind`は、`umask`を考慮して、`/tmp`内または書き込み可能なexFAT上に`S_IFSOCK`ノードを作成します。`connect`は名前空間を通じてパスを解決し、ノードの書き込み権限を確認し、ボリューム番号とinodeのペアでリスナーを見つけます。名前変更はバインディングを保持し、`unlink`は新しいソケットのために名前を解放します。開いている接続は、名前が削除された後も動作し続けます。最後のリスナーディスクリプタを閉じると、`unlink`までそのノードが残ります。9Pプロファイルでは、ノードはファイルサービスによって作成されます。[9P名前空間](../9p.ja.md#загрузочное-пространство-имён)

`accept`、`accept4`、および `connect` は、保留中のスレッドキャンセルをチェックします。ブロッキング操作の場合、POSIX サービスはスレッドの IPC アドレスによって待機を保存します。キャンセル時には、対応するソケットが開いている限りリスナーと開始された接続試行を保持したまま、待機を削除します。`send`、`sendto`、`sendmsg`、`recv`、`recvfrom`、および `recvmsg` は同じメカニズムを使用します。ソケットに対する通常の `read`、`readv`、`write`、および `writev` も、ワーカースレッドからの待機とキャンセルをサポートします。`MSG_WAITALL` のキャンセル時には、すでにコピーされたバイトはスレッドのバッファに残り、キャンセルされた待機はソケットから読み取らなくなります。

ワーカースレッドは、`socketpair` を介してペアを作成し、ソケットをリスニングモードにし、ローカルアドレスとリモートアドレスを取得できます。データグラムソケットの場合、アドレスは `connect(AF_UNSPEC)` を介してリセットできます。`shutdown(SHUT_WR)` の後、データキューが空になると、もう一方の端での保留中の読み取りは EOF を受信します。[ゲスト側チェック](tests/pthread-cancel-socket.c)

<a id="соединения-с-границами-сообщений"></a>

<a id="connections-with-message-boundaries"></a>

### メッセージ境界を持つ接続

`AF_UNIX/SOCK_SEQPACKET` は、`socketpair` を介した名前のないペアと、`bind`、`listen`、`connect`、および `accept4` を介した名前付き接続をサポートします。9P プロファイル内の名前は、ストリームソケットと同じ名前空間を経由します。Rust API の `socketpair(AF_UNIX, SOCK_SEQPACKET, 0)`、`send(a, b"hello", 0)`、`recv(b, &mut buffer, 0)` シナリオから始めます。[ゲスト側シナリオ](src/bin/probes/unix_seqpacket.rs) · [接続キュー](src/descriptors/connect.rs) · [I/O アダプタ](src/server/pipe_io/packet.rs)

各送信は、最大3968バイトの1つのメッセージを形成します。`recvmsg`は、空のメッセージを含むメッセージ全体に対して`MSG_EOR`を設定し、データ切り捨て時に`MSG_TRUNC`を設定します。`MSG_WAITALL`は単一メッセージ内で読み取り、`SCM_RIGHTS`はメッセージとともに最大32個のオープン記述を転送します。`sendto`は確立された接続を使用し、`recvfrom`は指定されていれば送信者の名前を返します。受信側`recvmsg`におけるPOSIXフラグ`MSG_EOR`により、空のメッセージをEOFと区別できます。[POSIXソケット](https://pubs.opengroup.org/onlinepubs/9799919799/functions/socket.html) · [POSIX recvmsg](https://pubs.opengroup.org/onlinepubs/9799919799/functions/recvmsg.html)

`shutdown(SHUT_WR)` の後、受信側はキューを排出し、EOF を受信します。逆方向は開いたままです。未読の受信メッセージがある状態で閉じること、および保留中の `accept` 接続があるリスナーを閉じることは、相手側に単一の `ECONNRESET` イベントを与えます。それは `SO_ERROR` の最初の送信、受信、または読み取り呼び出しによって受信されます。[メッセージキュー](src/descriptors/packet.rs)

空のキューは`accept`をブロックするか、`O_NONBLOCK`の下で`EAGAIN`を返します。`poll`と`select`は、`accept`が接続を受け入れ可能なときにリスナーの読み取り準備状態を報告します。プロファイルは、空きストリームバッファが利用可能な場合、リスナーあたり最大8個の保留接続をサポートします。キューが満杯になると、`connect`はゲストの単調クロックに従って最大5秒待機します。`O_NONBLOCK`モードでは`EINPROGRESS`を返し、待機中の繰り返し呼び出しは`EALREADY`を返します。`SA_RESTART`なしでインターセプトされたシグナルは、接続試行を保持したまま、`EINTR`でブロッキング呼び出しを中断します。`SA_RESTART`の下では、呼び出しは元の期限内で同じ試行を待ち続けます。期限が満了すると、試行は`ETIMEDOUT`から削除されます。`poll`と`select`は書き込み準備状態によって完了を通知し、`getsockopt(SOL_SOCKET, SO_ERROR)`は遅延エラーを返してクリアします。[POSIX connect](https://pubs.opengroup.org/onlinepubs/9799919799/functions/connect.html) · [POSIX sigaction](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigaction.html) · [POSIX accept](https://pubs.opengroup.org/onlinepubs/9799919799/functions/accept.html)

<a id="блокировки-диапазонов"></a>

<a id="range-locks"></a>

### 範囲ロック

通常ファイルの場合、`F_GETLK`、`F_SETLK`、`F_SETLKW`、およびコマンド `F_OFD_*` は、C の `fcntl(fd, command, &flock)` または Rust の `lock::fcntl_lock` を介して利用可能です。`lockf` は同じプロセスロックを使用します。ファイルの先頭、現在位置、およびファイルの終端を基準とする範囲がサポートされます。長さ 0 は、最大オフセットまでのすべてのバイト（その後追加されるバイトを含む）を対象とします。ロックはアドバイザリであり、ロック要求時に適用されます。

プロセスロックは、同じファイルに対するそのディスクリプタのいずれかが閉じられたとき、およびプロセス終了後に解放されます。`fork` の後、ディスクリプタが継承されれば、子はオープン記述への参照を受け取ります。記述ロックは、少なくとも 1 つのディスクリプタがそれを参照している限り有効です。`FD_CLOEXEC` を閉じる場合も同じ規則に従います。

非ブロッキング要求は `EAGAIN` を介して競合を報告します。ブロッキング要求は、待機前に絶対範囲を記憶します。傍受されたシグナルは、取得せずに `EINTR` でそれを終了させます。プロセス所有者間で検出された待機サイクルは `EDEADLK` を生成します。サービスの制限は保持範囲 64 個です。[C ABI](include/fcntl.h) · [ゲスト側の例](src/bin/lock-probe.rs) · [POSIX fcntl](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fcntl.html)

<a id="синхронная-запись"></a>

<a id="синхронное-чтение-и-запись"></a>

<a id="synchronous-read-and-write"></a>

### 同期読み取りと書き込み

ワーカー pthread は、別のスレッドからの `MAP_SHARED` による書き込みの後で `fsync`、`fdatasync`、または `sync` を呼び出せる。exFAT では、ゲストテストが読み取り専用ボリュームで再起動後の保存バイトを検証する。[書き込みチェック](src/bin/exfat-probe.rs) · [再起動後のチェック](../tests/exfat.py)

`sync()` は共有マッピングからの保留中の書き込みをそのストレージへフラッシュし、ボリュームのルート `fid` 上で `Tfsync` を介して永続ボリュームの完全なフラッシュを要求する。これは `/storage/data` の下にマウントされたボリュームでも機能する。システムコールはアプリケーション記述子を必要としない。Rust API は操作の結果を返すが、C の `sync(void)` には戻り値がない。[POSIX sync](https://man7.org/linux/man-pages/man3/sync.3p.html)

`fsync(fd)` はファイルのデータをメタデータとともに保存するよう要求する。`fdatasync(fd)` はデータとそれを読み取るために必要なメタデータを要求する。9P では、これらのバリアントは開かれた `fid` 上で `Tfsync` として渡される。RAM へのエクスポートはメモリ内での完了を確認する。

`fsync`、`fdatasync`、および `msync` は、POSIX サービスを要求する前に保留中のスレッドキャンセルをチェックします。キャンセルが無効な場合、同期が実行され、キャンセル要求は状態が復元された後の次のキャンセルポイントまで保持されます。[ゲスト側チェック](tests/pthread-cancel-sync.c)

`sysconf(_SC_FSYNC)`、`<unistd.h>` 内のマクロ `_POSIX_FSYNC`、およびコマンド `getconf _POSIX_FSYNC` は、ファイル同期オプションの値 `202405` を報告する。[POSIX sysconf](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/unistd.h.html)

アプリケーションは `#if` 内で、`_POSIX_MONOTONIC_CLOCK`、`_POSIX_SHARED_MEMORY_OBJECTS`、`_POSIX_JOB_CONTROL`、および `_POSIX_SAVED_IDS` もチェックできます。対応する要求 `sysconf()` と `getconf` は同じ値を与えます。[ゲスト C アプリケーションからのチェック](tests/sysconf-options.c)

フラグ `O_SYNC` と `O_DSYNC` は `write`、`pwrite`、および `writev` に適用される。フラグはオープン記述に保存され、`dup` または `fork` の後に `F_GETFL` を介して可視になる。両方が設定されている場合、`O_SYNC` が適用される。マルチブロック `writev` は、受け入れられたデータの後に単一の `Tfsync` を送信する。フラッシュエラー時には、呼び出しはエラーを返し、以前のオフセットを保持する。ストレージはすでにデータを受け入れている可能性がある。[ゲスト例](src/bin/sync-probe.rs) · [POSIX write](https://pubs.opengroup.org/onlinepubs/9799919799/functions/write.html)

`O_RSYNC` は通常ファイルで利用可能です。`read`、`pread`、`readv`、および `preadv` の前に、ファイルサービスは共有マッピングを介した書き込みを含む保留中の書き込みを完了します。デフォルトおよび `O_DSYNC` では、データと読み取りに必要なメタデータが同期されます。`O_SYNC` では、サービスはバイトを返す前に読み取り時に更新されたメタデータも保存します。9P プロファイルでは、このために `Tfsync` が使用されます。`F_SETFL` は共有のオープンファイル記述の同期フラグを設定します。[ゲスト側チェック](src/bin/sync-probe.rs) · [POSIX open](https://pubs.opengroup.org/onlinepubs/9799919799/functions/open.html)

`pathconf(path, _PC_SYNC_IO)` と `fpathconf(fd, _PC_SYNC_IO)` は、同期 I/O をサポートするファイルに対して `1` を返します。ディレクトリ、パイプ、およびその他のサポートされていないオブジェクトの場合、Rust は `None` を返し、C は `-1` を返して `errno` を保持し、`getconf _POSIX_SYNC_IO путь` は `undefined` を出力します。パス解決とディスクリプタのエラーは通常どおり返されます。[POSIX pathconf](https://man7.org/linux/man-pages/man3/fpathconf.3p.html)

9P を介した exFAT チェックは、`MAP_SHARED` に書き込み、`O_RSYNC` で読み取りを実行し、同じディスクでゲストを再起動します。両方の同期モードで、再起動後、読み取り時に保存されたデータが読み取り可能でなければなりません。[exFAT ゲスト側チェック](../tests/exfat.py)

<a id="резервирование-места"></a>

<a id="space-reservation"></a>

### 空間予約

`_POSIX_ADVISORY_INFO`、`sysconf(_SC_ADVISORY_INFO)`、および `getconf _POSIX_ADVISORY_INFO` は `202405` リビジョンを報告します。通常の tmpfs ファイルでは、予約、I/O ヒント、およびバッファサイズの推奨が利用可能です。特定のボリュームでの予約のサポートは、`_PC_FALLOC` を介して確認できます。

ワーカー pthread は、`truncate`、`ftruncate` を介してファイルサイズを変更し、`posix_fallocate` を介して空間を予約できます。他のスレッドは、同じファイルに対する自身のディスクリプタを通じて新しいサイズを認識します。オープンファイルの共有位置は保持されます。[ゲスト側チェック](src/bin/semaphore-probe.rs)

`posix_fadvise(fd, offset, len, advice)` は、バイト範囲へのアクセスに関するヒント `POSIX_FADV_*` を受け入れます。長さ 0 は、オフセットから最大ファイル位置までの範囲を指定します。C はエラーコードを直接返し、`errno` を保持します。POSIX サービスはディスクリプタを検証し、パイプと FIFO には `ESPIPE` を、負の長さまたは不明なヒントには `EINVAL` を返します。負のオフセットは許可されます。現在のプロファイルでは、ヒントはキャッシュ設定を変更しないため、POSIX サービスのローカル状態でそれらを処理するのに十分です。位置とファイルサイズは保持されます。ワーカー pthread は、開いているファイルのヒントを渡すか、`mkfifoat` を介して FIFO を作成できます。開いている FIFO の場合、`posix_fadvise` は `ESPIPE` を返し、データ交換の機能を保持します。[C ヘッダ](include/fcntl.h) · [ゲスト側チェック](src/bin/file-probe.rs) · [POSIX posix_fadvise](https://pubs.opengroup.org/onlinepubs/9799919799/functions/posix_fadvise.html)

`posix_fallocate(fd, offset, len)` は Rust で、また C では [fcntl.h](include/fcntl.h) を介して利用可能です。書き込み可能な通常ファイルの場合、`offset + len` まで空間を予約し、必要に応じてサイズを増やします。既存のバイトとオープン記述の位置は保持されます。新しい領域はゼロとして読み取られます。C はエラーコードを直接返し、`errno` を保持します。`RLIMIT_FSIZE` は、そのバイトがすでにファイルサイズ内にある場合でも、要求された範囲の終端を制限します。制限を超えた場合、呼び出しは `EFBIG` を返し、`SIGXFSZ` を送信します。[POSIX posix_fallocate](https://man7.org/linux/man-pages/man3/posix_fallocate.3p.html)

tmpfs はファイルに既に割り当てられたメモリを使用する。通常の exFAT はアロケーションテーブルでクラスタを予約する。TexFAT は `EOPNOTSUPP` を返す。コピーオンライトでは既存のファイル内であっても新しいクラスタが必要になる場合があるためである。ユーザー POSIX サービスは 9P 拡張 `Tallocate` (216) を、32 ビットのオープン `fid` と 2 つの 64 ビットフィールド `offset` および `len` をリトルエンディアン順で付けて送信する。空の `Rallocate` (217) が予約を確認する。[9P ハンドラ](src/ninep/server.rs) · [ゲスト側チェック](src/bin/probes/file_allocation.rs)

`pathconf(path, _PC_FALLOC)` と `fpathconf(fd, _PC_FALLOC)` は、ボリュームが通常ファイルの予約をサポートしている場合に `1` を返す。この要求は読み取り用の記述子でも機能する。TexFAT、USTAR、およびサポートされていないオブジェクトタイプの場合、C は `errno` を保持したまま `-1` を返し、Rust は `None` を返す。`getconf _POSIX_FALLOC путь` は `1` または `undefined` を出力する。[POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fpathconf.html)

<a id="векторный-ввод-и-вывод"></a>

<a id="vector-input-and-output"></a>

### ベクトル入出力

`readv` と `writev` は、最大 16 個のバッファのリストにわたってリスト順にバイトを転送する。Rust では、バッファのスライスを渡す（例: `writev(fd, &[header, body])`）。C では、`<sys/uio.h>` の配列 `struct iovec` を渡す。長さゼロの要素はスキップされる。合計長が `SSIZE_MAX` を超えると、データ転送の前に `EINVAL` が発生する。

通常ファイルは `dup` と `fork` の後も共有オフセットを保持する。POSIX サービスは、9P がデータを複数のブロックに分けて転送する場合も含め、リスト全体を単一の要求で処理する。パイプでは、合計長が `PIPE_BUF` までの書き込みはアトミックである。パイプへの長いブロッキング書き込みは、他の書き込みとインターリーブする場合がある。端末は短い読み取りの境界を保持する。[Rust API](src/uio.rs) · [C ABI](include/sys/uio.h) · [ゲスト側の例](src/bin/uio-probe.rs)

`preadv(fd, buffers, offset)` と `pwritev(fd, buffers, offset)` は明示的な 64 ビットのオフセットを伴う同じリストを使用し、オープン記述の位置を保持する。`pwritev` は指定されたオフセットを使用し、`O_APPEND` が設定されている場合は `pwrite` のように振る舞う。パイプ、ソケット、または端末に対する位置指定呼び出しは、適切なアクセス方向に対して `ESPIPE` を返す。リストの一部が正常に転送された後にバッファエラーが発生した場合、既に転送されたバイト数を返す。C では、両方の関数は `<sys/uio.h>` で宣言されている。[Rust API](src/uio.rs) · [ゲスト側の例](src/bin/uio-probe.rs) · [preadv と pwritev](https://man.freebsd.org/cgi/man.cgi?query=preadv&sektion=2)

<a id="готовность-ввода-и-вывода"></a>

<a id="input-and-output-readiness"></a>

### 入出力の準備状態

`poll` は最大 32 個のファイルディスクリプタを受け付ける。ミリ秒単位のタイムアウトは単調時間で計測される。ゼロは即時チェック、負の値はイベントを待つ。パイプ、コンソール、および通常ファイルが利用可能であり、9P 経由で開かれたものも含まれる。クローズ、エラー、および無効なファイルディスクリプタのイベントは、要求されたマスクに関係なく返される。カノニカルコンソールは、行が入力された後または EOF 後に準備完了を報告する。シグナルハンドラは `EINTR` で待機を中断する。Rust API は `dcpu32_user::poll` にあり、C API は `<poll.h>` にある。[ゲスト側の例](src/bin/poll-probe.rs)

`ppoll` は同じ記述子のセットを使用し、相対的な `timespec` を受け入れる。正の小数マイクロ秒は切り上げられる。タイムアウトへのヌルポインタは無制限の待機を意味する。シグナルマスクが渡された場合、カーネルは記述子をチェックする前にそれをインストールし、終了時に元のものを復元する。一時マスク下でレディネスがシグナル配信と同時に発生した場合、`SA_RESTART` の下でも、呼び出しは `EINTR` を返す。[POSIX ppoll](https://pubs.opengroup.org/onlinepubs/9799919799/functions/poll.html)

`select` と `pselect` は、読み取り、書き込み、および例外条件用に別々の集合を受け付ける。0 から `nfds - 1` までのファイルディスクリプタが考慮され、集合の容量は 32 である。結果は 3 つの集合すべてで設定されたビット数である。`EBADF` および `EINTR` を含むエラー時には、入力集合は保持される。タイムアウトが満了すると、それらはクリアされる。9P 経由で開かれたものを含む通常ファイルは、要求されたすべての集合で準備完了である。パイプの EOF は読み取りの準備完了とみなされる。パイプとコンソールについては、このプロファイルに例外条件はない。`select` は秒とマイクロ秒で `timeval` を受け付け、その値を保持する。`pselect` は `timespec` と、`ppoll` の規則に従った一時マスクを受け付ける。Rust API は `dcpu32_user::select` にあり、C API は `<sys/select.h>` にある。[POSIX pselect](https://pubs.opengroup.org/onlinepubs/9799919799/functions/pselect.html)

<a id="сигналы-внутри-процесса"></a>

<a id="signals-within-a-process"></a>

### プロセス内のシグナル

`SA_SIGINFO` フラグは、ハンドラにシグナル番号、`siginfo_t` へのポインタ、および `ucontext_t` へのポインタを渡す。C では、関数を `sigaction` 構造体の `sa_sigaction` フィールドに割り当てる。Rust では、`SigAction::with_info` を介してアクションを作成する。両方のオブジェクトはハンドラの間有効である。`kill` と `raise` は `SI_USER`、PID、および送信者の実 UID を報告する。`SIGCHLD` は PID、実 UID、および子ステータスを `waitid` と同じコード `CLD_*` で報告する。カーネルからのシグナル、例えば `alarm` からのものは、`SI_KERNEL` を報告する。

コンテキストには、中断された実行のレジスタ、PC、およびマスクが含まれる。ハンドラから戻ると、カーネルが別途保存したコピーが復元される。[ゲスト側テスト](src/bin/signal-wait-probe.rs) · [POSIX sigaction](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigaction.html)

C のゲストアプリケーションは、`<setjmp.h>` から `setjmp`、`longjmp`、`_setjmp`、`_longjmp`、`sigsetjmp`、および `siglongjmp` を取得する。ジャンプまでアクティブなままの関数内で `if (sigsetjmp(env, 1) == 0)` を介して保存を検証する。最初の呼び出しはゼロを返し、ジャンプ後は渡された値が返されるか、ゼロが渡された場合は 1 が返される。`sigsetjmp(env, 1)` は `siglongjmp` を介した復元のためにシグナルマスクを保存する。ペア `setjmp` と `longjmp`、`_setjmp` と `_longjmp`、および `sigsetjmp(env, 0)` と `siglongjmp` は、ジャンプをまたいでマスクを変更しない。[POSIX setjmp](https://pubs.opengroup.org/onlinepubs/9799919799/functions/setjmp.html) · [POSIX sigsetjmp](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigsetjmp.html)

ジャンプ中に、カーネルは放棄されたハンドラフレームを解放し、代替スタックの状態を復元し、保存された継続アドレスをインストールする。ゲスト側テストは、両方の OS プロファイルで、ネストされたハンドラとマスク復元後の保留シグナルの配送をチェックする。[ゲスト側テスト](tests/jump.s)

ハードウェア例外は、それを引き起こしたタスク内でハンドラを呼び出す。`SIGILL` の場合、`si_addr` フィールドは命令を指し、`si_code` は `ILL_ILLOPC` または `ILL_PRVOPC` を報告する。`SIGSEGV` と `SIGBUS` の場合、`si_addr` フィールドにはアクセスの仮想アドレスが含まれる。`SEGV_MAPERR` はマッピングなし、`SEGV_ACCERR` は保護違反、`BUS_ADRALN` はミスアライメント違反、`BUS_ADRERR` は物理アクセスフォールトを意味する。

デフォルトの動作、ブロック、または同期シグナルの無視は、そのシグナルでタスクを終了させます。ゲストテストはハンドラから`dcpu32_user::exit`を介してプロセスを終了させ、これはC関数`_exit`に対応します。POSIXでは、そのようなハンドラからの通常のリターンは未定義とされています。[ゲストテスト](src/bin/vm-probe.rs) · [POSIXシグナル規則](https://pubs.opengroup.org/onlinepubs/9799919799/functions/V2_chap02.html#tag_16_04_03)

<a id="резервный-стек-обработчика"></a>

<a id="handler-alternate-stack"></a>

#### ハンドラの代替スタック

Cでは、書き込み可能な領域のアドレス、そのサイズ、および`ss_flags = 0`を含む`stack_t`構造体を`sigaltstack()`に渡します。Rustでは、`signal::sigaltstack(Some(SignalStack { … }))`を使用します。少なくとも`MINSIGSTKSZ`バイト（2048）を割り当てます。`SIGSTKSZ`の典型的なサイズは8192です。この領域は、スタックが無効化または置換されるまで必要です。メインスタックが利用できない場合でもハンドラが実行できるように、シグナルアクションに`SA_ONSTACK`を設定します。

状態クエリは、代替スタック上のハンドラ内で `SS_ONSTACK` を返す。ネストされたハンドラは現在の SP から継続する。`ucontext_t.uc_stack` では、フラグはハンドラに入る前の状態を表す。アクティブなスタックを変更しようとすると `EPERM` を返す。復帰後にスタックを無効化するには、`SS_DISABLE` を渡す。子は `fork()` で設定を継承する。成功した `exec()` はそれをリセットする。[ゲスト側テスト](src/bin/vm-probe.rs) · [POSIX sigaltstack](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigaltstack.html)

`alarm(seconds)` はプロセスごとに `SIGALRM` に対する単一の配送タイムアウトを設定する。カウントダウンは単調時間を使用する。新しい呼び出しはタイムアウトを置き換え、ゼロはそれをキャンセルする。以前の残り時間が秒に切り上げて返される。既に生成されたシグナルはキューに残る。`fork` 後の子はタイマーなしで開始し、`exec` はタイムアウトを保持する。Rust の呼び出しは `dcpu32_user::time` にあり、C の宣言は `<unistd.h>` にある。[ゲスト側チェック](src/bin/clock-probe.rs)

`sigwait` は、以前にブロックされた集合から 1 つの保留シグナルを受け付ける。複数の一致がある場合、カーネルは最小の番号を選ぶ。受け付けたシグナルのマスクとアクションは保持される。明示的に無視されたシグナルは生成時に破棄される。ブロックされた `SIGCHLD` はデフォルトアクションで受け付けられ、その後 `waitpid` を介して子ステータスを収集できる。待機中に外部のハンドラが実行される場合があり、その後ライブラリは待機を継続する。C の呼び出しはエラー番号を直接返し、成功時のみシグナル番号を書き込む。[POSIX sigwait](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigwait.html)

`sigwaitinfo()` と `sigtimedwait()` は同じブロックされた集合からシグナルを受け付け、原因と送信者情報を返す。`SIGCHLD` の場合、子の完全な終了コードが利用可能である。Rust では、両方の呼び出しは `SigInfo` を返す。C では、結果はシグナル番号であり、データはオプションのポインタを介して書き込まれ、エラーは `errno` を介して返される。

`sigwait`、`sigwaitinfo`、または `sigtimedwait` の遅延キャンセルは、シグナルをキューから削除せずに待機を停止する。`sigsuspend` のキャンセル時、マイクロカーネルはクリーンアップハンドラを呼び出す前に以前のマスクを復元する。[ゲスト側チェック](tests/pthread-cancel-signals.c)

`sigtimedwait()` は相対タイムアウトを単調クロックで計測し、マイクロ秒に切り上げる。ゼロのタイムアウトは既に保留中のシグナルをポーリングする。`EAGAIN` はタイムアウトの満了を意味し、`EINTR` は `SA_RESTART` でインストールされたものを含む外部ハンドラによる中断を意味する。C では、タイムアウトへのヌルポインタはタイムアウトなしの待機を指定する。[ゲスト側テスト](src/bin/signal-wait-probe.rs) · [POSIX sigtimedwait](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigtimedwait.html)

`sig2str()` は `SIG` 接頭辞なしのシグナル名をサイズ `SIG2STR_MAX` のバッファに書き込む。`str2sig()` は名前、10 進数、および `RTMIN+1` と `RTMAX-1` の形式のエントリを受け付ける。エラー時には、結果と `errno` が保持される。Rust は `signal::signal_name()` と `signal::signal_number()` を提供する。[C ヘッダ](include/signal.h) · [POSIX sig2str と str2sig](https://pubs.opengroup.org/onlinepubs/9799919799/functions/str2sig.html)

`<signal.h>`の`psignal()`と`psiginfo()`は、シグナルの説明を`stderr`に書き込みます。空でないプレフィックスは、コロンとスペースで説明から区切られます。これらの関数と`perror()`は通常のストリームバッファリングを使用し、そのオリエンテーションを保持します。出力が成功すると`errno`が保持され、書き込みエラーが発生すると`errno`とストリームのエラーインジケータが設定されます。[POSIX psiginfo](https://pubs.opengroup.org/onlinepubs/9799919799/functions/psiginfo.html) · [POSIX perror](https://pubs.opengroup.org/onlinepubs/9799919799/functions/perror.html)

`sigqueue()`は1つのプロセスにシグナルを送信します。Cでは`union sigval`を渡し、Rustでは元の32ビット値を渡します。受信側は、`sigwaitinfo()`、`sigtimedwait()`、または`SA_SIGINFO`を持つハンドラから`SI_QUEUE`上の`si_value`を読み取ります。単一の番号の場合、送信順序は保持されます。保留中のリアルタイムシグナルのうち、最も小さい番号が選択されます。範囲`SIGRTMIN…SIGRTMAX`には、25から32までの8つの番号が含まれます。

各送信者は、すべての受信者にわたって最大 32 個の保留エントリを持てる。各受信者のキューも 32 個のエントリを保持する。それを満たすと `EAGAIN` を返す。シグナルの受信またはリセットはエントリを解放する。通常の `kill()` と `raise()` は同じ番号の繰り返しをマージする。子は保留シグナルなしで開始し、別のプロセスのキューに既に配送されたエントリは、送信者の終了後も保持される。[ゲスト側テスト](src/bin/signal-wait-probe.rs) · [POSIX sigqueue](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sigqueue.html)

`sigsuspend`はマスクをアトミックに置き換え、シグナルの配信を待ちます。ハンドラは一時的なマスクと`sigaction`の規則で実行されます。ハンドラから戻ると、カーネルは以前のマスクを復元し、`SA_RESTART`の下でも呼び出しは`EINTR`で完了します。`pause`は現在のマスクで待機します。プロセスの停止と無視アクションのシグナルは待機を保持します。Rustの呼び出しは`dcpu32_user::signal`にあり、Cヘッダーは`<signal.h>`と`<unistd.h>`です。[ゲスト例](src/bin/signal-wait-probe.rs)


`raise`、`sigaction`、`sigprocmask`、および `sigpending` がサポートされている。Rust ではそれらは `dcpu32_user::signal` にあり、C インターフェースには `signal` とシグナル集合の操作も含まれる。`raise` は復帰前にブロックされていないシグナルを配送する。同じシグナルの複数のブロックされたインスタンスはマージされる。`sigprocmask` はユーザーコードへの復帰時にブロックされていないシグナルを配送する。

ハンドラはシグナル番号を受け取る。通常の復帰時には、カーネルは中断されたレジスタとマスクを復元する。`fork` はモードとマスクを継承し、子の保留シグナルリストは空で開始する。`execve` と `fexecve` ではハンドラはリセットされるが、無視、マスク、および保留シグナルは保持される。`SIGKILL` と `SIGSTOP` はブロックもキャッチもできない。現在のプロファイルは番号 1–21 と最大 8 つのネストされたハンドラをサポートする。ハードウェア例外のキャッチはまだ利用できない。[ゲスト側の例](src/bin/fork-probe.rs) · [配送ポリシー](../kernel/src/scheduler/signal.rs) · [C ヘッダ](include/signal.h)

`kill(pid, sig)` は Rust と C から動作する。正の PID はプロセスを選択し、ゼロは呼び出し元のグループを選択し、−1 より小さい負の PID はその番号の剰余を持つグループを選択し、−1 はすべてのユーザープロセスを選択する。シグナル 0 は存在と権限をチェックする。カーネルは、実効 UID が 0 である場合、または送信者の実効 UID もしくは実 UID が受信者の実 UID もしくは保存 UID と一致する場合に送信を許可する。POSIX サービスは、`setuid`、`seteuid`、およびイメージ変更の確認においてこれらの UID を渡す。グループ呼び出しは、少なくとも 1 つのターゲットにアクセス可能であれば成功する。

`<signal.h>`の`killpg(pgid, sig)`は、`kill(-pgid, sig)`と同じ規則で、1より大きい番号のグループにシグナルを送信します。1以下の番号では、DCPU-32は`EINVAL`を返します。Rustでは、`dcpu32_user::signal::killpg`を使用します。[POSIX killpg](https://pubs.opengroup.org/onlinepubs/9799919799/functions/killpg.html)

ユーザーハンドラを持つブロックされていないシグナルは、`waitpid`、パイプの遅延読み取りまたは書き込み、および端末入力の待機からプロセスを起こす。POSIX サービスは、プロセスがまだ待機している間にキャンセルを確認する。ハンドラの後、データを転送しなかった呼び出しは `EINTR` で完了するか、`SA_RESTART` の下で再試行される。データの一部が既に転送されている場合、呼び出しはそのカウントを返す。端末が入力を待つ間、サービスは他のプロセスからの要求の処理を続ける。読み取りがキャンセルされたとき、カノニカル行の入力済み部分は保持される。[端末テスト](src/bin/terminal-probe.rs) · [パイプテスト](src/bin/pipe-probe.rs)

`SIGSTOP` および `SIGTSTP` のデフォルト動作は、保留中の IPC を保持したままプロセスを停止させる。プロセスは `SIGTSTP` をブロック、無視、または捕捉できる。`SIGTSTP`、`SIGTTIN`、`SIGTTOU` のデフォルト動作は停止である。孤児となったグループでは、デフォルト動作はそのようなシグナルを破棄する。`SIGCONT` は、シグナルがマスクまたは無視されていてもプロセスを再開させる。同じセッションのメンバーは、UID に関係なく `SIGCONT` を送信できる。停止シグナルを生成すると保留中の `SIGCONT` がクリアされ、`SIGCONT` を生成すると保留中の停止シグナルがクリアされる。`waitpid` は `WUNTRACED` を伴うと停止を報告し、`WCONTINUED` を伴うと継続を報告する。各ステータスは一度だけ発行される。C ではこれらは `WIFSTOPPED`、`WSTOPSIG`、`WIFCONTINUED` によって解析される。Rust では、停止ステータスは下位バイトが `0x7f` でシグナル番号が上位バイトにあり、継続ステータスは `0xffff` に等しい。`tcgetpgrp` と `tcsetpgrp` は、制御コンソールのファイルディスクリプタとそのブートセッション内のグループに対して機能する。`ISIG` では、文字 `VINTR`（デフォルトでは Ctrl+C）が保留中の読み取りを持たないプロセスを含むフォアグラウンドグループ全体に `SIGINT` を送信する。文字 `VSUSP`（デフォルトでは Ctrl+Z）は同じグループに `SIGTSTP` を送信する。ゼロは対応する制御文字を無効にする。シグナルを送信する前に、`NOFLSH` がオフであれば端末は蓄積された入力を破棄する。Ctrl+C では、対話型の `sh` が現在のコマンドをクリアし、プロンプトを再び表示する。Unix では、`--console` を付けて起動すると制御バイトがゲストに渡される。実際の TTY では `stty` を使用し、正常終了またはエラー時に設定を復元する。対話型シェルはパイプライン全体にフォアグラウンドグループを割り当て、停止または終了後に端末を戻す。停止したグループの保留中の読み取りは `fg` の後に再開される。[シェルパイプライン](../programs/README.ja.md#как-проследить-конвейер)

制御コンソールからのバックグラウンド読み取りは、非ブロッキングモードであってもグループに `SIGTTIN` を送信する。呼び出し元プロセスが `SIGTTIN` を無視またはブロックする場合、またはそのグループが孤児である場合、読み取りは `EIO` を返す。`SIGCONT` の後、遅延読み取りは UART が沈黙していてもフォアグラウンドグループを再び確認する。

フラグ `TOSTOP` を伴うバックグラウンド記録、および呼び出し `tcsetattr` と `tcsetpgrp` は、端末が変更される前にグループ `SIGTTOU` に送信する。`SIGTTOU` を無視またはブロックすると操作が許可される。この例外のない孤児グループでは `EIO` が適用される。デフォルトでは `TOSTOP` はオフである。ハンドラ `SA_RESTART` を伴うシグナルでは、カーネルはデータをまだ転送していないか端末を変更していない場合に操作を繰り返す。[ゲストチェック](src/bin/foreground-probe.rs)

プロセスが終了すると、カーネルはグループが同じセッションの別のグループにある親への最後の接続を失ったかどうかを確認する。そのようなグループに停止したプロセスが残っている場合、各生存メンバーはまず `SIGHUP` を、次に `SIGCONT` を受け取る。PID 1 によるシステムによる引き取りは、`waitpid` を介してステータスを取得する能力を保持するが、ジョブ制御のための新しい接続を作成しない。PID 1 自体によって開始された通常の子はこの接続を保持する。`setpgid` と `setsid` は現在のメンバーシップを変更し、孤児通知は終了時に生成される。[POSIX ルール](https://pubs.opengroup.org/onlinepubs/9799919799/functions/_Exit.html)

`SIGCHLD` は子の停止、継続、終了を親に通知する。デフォルトでは通知は無視され、ステータスは `waitpid` を介して利用可能である。`SA_NOCLDSTOP` はステータスを保持したまま停止および継続の通知を抑制する。明示的な `SIG_IGN` または `SA_NOCLDWAIT` では、終了した子はステータスや終了通知なしに直ちに解放される。一致する子がなくなると、待機中の `waitpid` は `ECHILD` を返す。複数の待機中の `SIGCHLD` はマージされる。シグナルがブロックされている場合、最後に利用可能なステータスを読み取ると保留中の通知がクリアされる。

<a id="календарное-время-utc"></a>

<a id="utc-calendar-time"></a>

## UTC カレンダー時刻

C では、`<time.h>` をインクルードし、`gmtime_r(&seconds, &result)` を呼び出す。ここで `seconds` は Unix エポックからの秒数で表した `time_t` である。`gmtime` は次の成功した呼び出しで上書きされるバッファを使用する。結果にはゼロの UTC オフセット、`tm_isdst == 0`、および静的文字列 `UTC` が含まれる。年が `tm_year` に収まらない場合、関数は `NULL` を返し、`errno` を `EOVERFLOW` に設定する。

Rustでは、`dcpu32_user::calendar::CivilTime::from_epoch(seconds)`を使用します。これは、任意の`i64`に対して、1から12への絶対的な年と月を返します。同じ計算は、選択されたゾーンのオフセットを適用した後、`date`によって使用されます。[実装](src/calendar.rs) · [ゲストチェック](src/bin/clock-probe.rs) · [POSIX gmtime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/gmtime.html)

<a id="локальное-календарное-время"></a>

<a id="local-calendar-time"></a>

## ローカルカレンダー時刻

`localtime` と `localtime_r` はアプリケーション環境から `TZ` を使用する。`tzset()` は `tzname[0]` と `tzname[1]`、フラグ `daylight`、および UTC より西の秒数で表した `timezone` を更新する。両方の変換関数もこれらの変数を更新する。`tm_gmtoff` は UTC より東の秒数で表され、`tm_zone` は選択された季節の略称を指す。`TZ` を変更した後、新しい結果を取得すること。`localtime` と `gmtime` は共有の静的 `struct tm` を使用する。

POSIX ルールを持つ文字列、例えば `EST5EDT,M3.2.0,M11.1.0` がサポートされ、組み込み名 `UTC`、`GMT`、`Etc/UTC`、`:UTC` も同様である。`TZ` の空、欠落、またはサポートされていない値は UTC を意味する。Libc は `Europe/London` などの IANA 名をゲストの名前空間にある `/usr/share/zoneinfo` から読み込む。データベースを更新するには、`os` で `make shell-image TZDATA_DIR=/path/to/zoneinfo` を実行してアーカイブを再構築する。既定ではホストの `/usr/share/zoneinfo` を使用する。`dcpu32_user::calendar::TimeZone` モジュールは、ゲストユーティリティが使用する遷移ルールを含め、明示的に渡されたゾーンで計算を実行する。[POSIX localtime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/localtime.html) · [POSIX tzset](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tzset.html)

`mktime(&tm)`は逆変換を実行します。符号付きカレンダーフィールドを正規化し、成功すると`localtime`と同じ方法で`struct tm`を埋めます。ゼロの`tm_isdst`は標準オフセットを選択し、正の値は定義されている場合に夏時間オフセットを選択します。負の`tm_isdst`では、繰り返される時間は早い方の瞬間が優先され、スキップされた時間は標準オフセットによって解決されます。値`-1`は、UTCでの年の1969の最後の秒を意味する場合があります。オーバーフロー時、関数は`EOVERFLOW`を設定し、`tm_wday`を保持するため、このメンバーは結果を確認するために事前に`-1`に設定できます。[POSIX mktime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/mktime.html)

<a id="локали-и-кодировки"></a>

<a id="locales-and-encodings"></a>

## ロケールとエンコーディング

`localedef`は、式`yesexpr`と`noexpr`を持つコンパイル済みの`LC_MESSAGES`レコードをインストールします。たとえば、ファイル`responses`からの定義はコマンド`localedef -i responses /tmp/example`でインストールでき、その後新しいプロセスで`LOCPATH=/tmp LC_MESSAGES=example locale -k LC_MESSAGES`を介して読み取ることができます。オペランドにパスがない場合、`/usr/lib/locale/<имя>`が使用されます。libcは、まずディレクトリ`LOCPATH`でレコードを検索し、次に`/usr/lib/locale`で検索します。CとPOSIXでは、組み込み式が使用されます。コンパイル済みデータは、9Pを含むPOSIXファイルを介して読み取られます。[コンパイラ](../programs/src/bin/localedef.rs) · [レコード形式](src/locale_data.rs) · [ゲストチェック](../tests/localedef.py)

`LC_NUMERIC`の場合、ソースは`decimal_point`、`thousands_sep`、および`grouping`を指定します。たとえば、`grouping 3;2`は区切り文字`.`で`12.34.56.789`を出力します。最後の値`-1`はグループ化を停止します。コマンド`localedef -i numbers /tmp/example`でセクションをインストールし、`LOCPATH=/tmp LC_NUMERIC=example`を介して選択します。小数点は現在1つのASCIIバイトを占めます。グループ区切り文字は複数のバイトを占める場合がありますが、1文字を表します。別のカテゴリをインストールすると、同じディレクトリ内の他のカテゴリのファイルが保持されます。

`LC_MONETARY` は通貨記号とコード、別個の通貨区切り文字、グループ化、精度、符号、およびその配置を設定する。セクションをコマンド `localedef -i money /tmp/example` でインストールし、次に `LOCPATH=/tmp LC_MONETARY=example` を介して選択する。`locale -k LC_MONETARY`、`localeconv`、`strfmon`、`strfmon_l` はこのレコードを使用する。国内形式と国際形式で異なるルールを設定できる。`LC_NUMERIC` は通常の数値の書式設定を独立して制御する。

`LC_TIME` は日付と時刻のテンプレート、曜日名と月名、および午前と午後の表示を設定する。セクションをコマンド `localedef -i calendar /tmp/example` でインストールし、次に `LOCPATH=/tmp LC_TIME=example date '+%c'` を実行する。同じデータは `strftime`、`wcsftime`、`strptime`、`nl_langinfo` によって使用される。欠落フィールドには C の値が使用される。個々の形式 `alt_mon` と `ab_alt_mon` が欠落している場合、`mon` と `abmon` の名前が使用される。キー `alt_digits` はゼロから始まる整数値に対して最大 100 個の表示を指定する。修飾子 `%O` はこれらの表示を使用し、`nl_langinfo(ALT_DIGITS)` は完全なリストを返す。キー `era`、`era_d_fmt`、`era_t_fmt`、`era_d_t_fmt` は修飾子 `%E` の暦年代と形式を設定する。年代は完全な日付によって選択されるため、遷移は年の途中に落ちる場合がある。`nl_langinfo` は年代の説明とテンプレートを提供する。コンパイラはカレンダー文字列を Unicode で格納し、`-f` を介して選択された組み込みエンコーディングで表現できることを検証する。バイトカレンダー API `date` と `locale` はこのエンコーディングを使用し、`wcsftime` はワイド文字を返す。

`<locale.h>`、`setlocale`、`localeconv`、`newlocale`、`duplocale`、`freelocale`、`uselocale`、および`getlocalename_l`が利用可能です。組み込み名`"C"`と`"POSIX"`は、正規名`"C"`を持つ単一のロケールを表します。空の名前は、`LC_ALL`、カテゴリ変数、および`LANG`の順にロケールを選択します。サポートされていない名前が選択された場合はエラーになります。Cロケールでは、`localeconv`は小数点と空のグループ化を報告します。`ru_RU.UTF-8`では、カテゴリ`LC_NUMERIC`が3桁ごとのグループ間にカンマと非改行スペースを設定します。小数点記号は`printf`、`scanf`、および`strtod`とそれらのワイド版で使用されます。`printf`のフラグ`'`はグループ化を有効にします。`strftime_l`は明示的なロケールへのハンドルを受け付けます。[Cヘッダー](include/locale.h) · [POSIX locale.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/locale.h.html)

`getlocalename_l(category, LC_GLOBAL_LOCALE)` は呼び出しスレッドにロケール名のスナップショットを返します。そのスレッドが再びグローバルロケールを照会するか終了するまで有効です。 [POSIX](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getlocalename_l.html)

`uselocale(locale)` は呼び出しスレッドの選択を変更し、その前のハンドルを返す。`uselocale(NULL)` は現在の選択を照会する。新しい pthread は `LC_GLOBAL_LOCALE` で開始する。`fork()` 後の子プロセスは呼び出しスレッドの選択を受け取る。[ゲストチェック](tests/pthread-keys.c)

`setlocale(LC_CTYPE, "C.UTF-8")` はマルチバイト変換のために UTF-8 を有効にする。選択は明示的な `locale_t` オブジェクトでも利用可能である。混合ロケールでは、`setlocale(LC_ALL, NULL)` によって返される文字列に各カテゴリの選択が含まれ、`setlocale()` に戻すことができる。残りのカテゴリでは、組み込みの `C.UTF-8` が C ロケールデータを使用する。

`LC_CTYPE=C.ASCII`は厳密な7ビットエンコーディングを有効にします。`nl_langinfo(CODESET)`は`ASCII`を返します。バイト`0x80`およびASCII外のワイド文字は、`mbrtowc`と`wcrtomb`を介して変換されると`EILSEQ`を生成します。`<code_set_name> US-ASCII`を含む幅レコードは同じ規則を使用します。

カテゴリ`LC_CTYPE`は`ru_RU.CP1251`、`ru_RU.KOI8-R`、`ru_RU.CP866`、および`ru_RU.ISO-8859-5`も受け付けます。これらの名前はシングルバイト変換、文字クラス、および大文字小文字を選択します。たとえば、`ru_RU.CP1251`ではバイト`0xA8`が`Ё`に変換され、`tolower`は`ё`に対して`0xB8`を返します。環境で`LC_CTYPE=ru_RU.CP1251`を使用するか、`newlocale(LC_CTYPE_MASK, "ru_RU.CP1251", NULL)`を使用してください。`LC_NUMERIC` もこれら4つの名前を受け付け、選択したコードページのコンマと改行しない空白を使用します。`LC_COLLATE` も同じ名前を受け付け、選択したコードページでデコードした文字列にロシア語の順序を適用します。`LC_TIME` も同じ名前を受け付け、日付と時刻のバイト文字列に選択したコードページを使います。 `LC_MONETARY` は国内通貨表記に `руб.`、国際表記に `RUB` を使います。`LC_MESSAGES` はロシア語の肯定と否定の回答を認識します。`LC_ALL` で6つのカテゴリをまとめて選択できます。[エンコーディング](src/encoding.rs) · [ゲストチェック](tests/uchar.c)

`nl_langinfo(CODESET)` は呼び出しスレッドの `LC_CTYPE` からエンコーディングを取得する。`nl_langinfo_l()` は渡されたオブジェクトを使用する。C の結果は `ISO-8859-1`、`C.UTF-8` の場合は `UTF-8` である。`RADIXCHAR` は小数点を返し、`D_T_FMT` は日付と時刻の形式を返す。不明なセレクタと欠落したオプションデータは空文字列を生じる。[C ヘッダー](include/langinfo.h) · [POSIX nl_langinfo](https://pubs.opengroup.org/onlinepubs/9799919799/functions/nl_langinfo.html)

`localedef` によってセクション `LC_CTYPE` からコンパイルされたクラスは、`isalpha`、`iswalpha`、および明示的なロケールを持つ変種を含む他の標準分類子で使用される。バイト関数はまずバイトを選択されたエンコーディングの文字に変換する。`iswctype` は同じデータを使用する。コンパイル済みレコードからのルール `toupper` と `tolower` は、ワイド大文字小文字変換、および `strcasecmp` と `wcscasecmp` でも適用される。大文字小文字テーブルのない古いクラスレコードは、そのエンコーディングの組み込みルールを使用する。`charclass` からの名前付きクラスは `wctype` と `wctype_l` で利用可能である。`iswctype` は Unicode スカラーをチェックし、`regcomp` は文字クラスを照合するために選択された `LC_CTYPE` を使用する。[レコード形式](src/locale_data/classes.rs)

`wcwidth` と `wcswidth` は現在の `LC_CTYPE` の列テーブルを使用する。`WIDTH` または `WIDTH_DEFAULT` からコンパイルされたレコードは、`LOCPATH=/tmp LC_CTYPE=example` を介して、またはその名前を `newlocale` に渡すことによって選択できる。ヌル文字はゼロ列を占め、制御文字およびその他の非印字文字は `-1` を生じる。[レコード形式](src/locale_data/width.rs) · [ゲストチェック](../tests/localedef.py)

`iconv_open("UTF-8", "ISO-8859-1")`はPOSIXロケールエンコーディングからUTF-8への変換を開きます。UTF-8、UTF-16LE、UTF-16BE、ISO-8859-1、ASCII、Windows-1251、KOI8-R、CP866、ISO-8859-5、Windows-1252、およびISO-8859-15のすべての組み合わせがサポートされています。Windows-1251のバイト`0x98`は未定義であり、通常の変換中に`EILSEQ`を生成します。UTF-16では、バイト順はエンコーディング名によって設定され、U+FEFFは通常の文字として渡されます。`E2BIG`または`EINVAL`を使用すると、関数は入力カーソルを最初の未処理文字に保持します。アプリケーションは次の出力バッファを提供するか、不完全な入力シーケンスを完了できます。null入力ポインタでの呼び出しは、出力なしでコンバータをリセットします。null文字は通常の文字として変換されます。

出力エンコーディングに文字が含まれていない場合、デフォルトでは `?` が出力される。接尾辞 `//TRANSLIT` は一般的なラテン文字と記号を近似 ASCII 表現に置き換える。例えば、`€` を `EUR` に置き換える。接尾辞 `//NON_IDENTICAL_DISCARD` と `//IGNORE` は表現できない文字をスキップし、`//IGNORE` は次の有効な文字の前の無効なバイトもスキップする。成功した呼び出しは、正確な表現を持たない入力文字の数を返す。ハンドルは `iconv_close()` への呼び出しによって解放される。[C ヘッダー](include/iconv.h) · [実装](src/ffi/iconv.rs) · [POSIX iconv](https://pubs.opengroup.org/onlinepubs/9799919799/functions/iconv.html)

`<ctype.h>` は C ロケールで文字クラスと大文字小文字変換を提供する。`isspace` は垂直タブを含み、`isblank` はスペースと水平タブを認識する。分類関数は `unsigned char` または `EOF` を受け入れる。`*_l` 変種は明示的なロケールを受け入れる。これらの同じハンドルは `strcoll_l`、`strxfrm_l`、`strcasecmp_l`、`strncasecmp_l`、`strerror_l` に渡すことができる。[C ヘッダー](include/ctype.h) · [POSIX ctype.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/ctype.h.html)

`<wctype.h>` はワイドクラス `isw*`、変換 `towlower` と `towupper`、および明示的なロケールを持つその変種を提供する。`wctype("alpha")` と `wctrans("toupper")` は `iswctype` と `towctrans` のハンドルを返す。不明な名前はヌルハンドルを生じる。C ロケールでは、ワイド関数は ASCII ルールを適用する。`C.UTF-8` では、`LC_CTYPE` は Unicode 文字クラスと単純な大文字小文字変換 17.0.0 を使用する。`iswdigit` と `iswxdigit` は ASCII 集合を保持し、`WEOF` は大文字小文字変換中に保持される。[C ヘッダー](include/wctype.h) · [POSIX wctype.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/wctype.h.html)

テーブルは libc に含まれている。再現するには、UCD アーカイブ 17.0.0 を展開し、プロジェクトルートから `python3 scripts/generate-unicode-ctype.py /путь/к/ucd > os/user/src/encoding/case/unicode17.rs` を実行する。[Unicode アーカイブ 17.0.0](https://www.unicode.org/Public/17.0.0/ucd/UCD.zip) · [Unicode テーブルジェネレータ](../../scripts/generate-unicode-ctype.py) · [Unicode データライセンス](src/encoding/case/UNICODE-LICENSE.txt)

`<wchar.h>` はバイトと `wchar_t` の間の変換を提供する。これには `mbrtowc`、`wcrtomb`、および再開可能な位置を持つ文字列変種が含まれる。C ロケールは 256 バイト値を同じ名前のワイドコードにマップする。`C.UTF-8` では、これらの関数は文字あたり 1 から 4 バイトを使用する。`MB_CUR_MAX` は選択されたロケールを反映する。不完全な入力文字は 4 バイトの `mbstate_t` に格納される。UTF-8 外のバイトの組み合わせは `EILSEQ` を生じる。[C ヘッダー](include/wchar.h) · [POSIX 文字エンコーディング](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap06.html#tag_06_02)

`<uchar.h>` を介して、関数 `mbrtoc16` と `mbrtoc32` は選択されたロケールのバイトを UTF-16 および UTF-32 コード単位に変換する。`C.UTF-8` では、`mbrtoc16` への次の呼び出しが格納された下位サロゲートを結果 `(size_t)-3` で出力する。逆方向では、`c16rtomb` が上位サロゲートを `mbstate_t` に格納し、0 を返す。完全なペアは `C.UTF-8` で 4 バイトを生じ、C ではエラー `EILSEQ` を生じる。[ゲストテスト](tests/uchar.c)

ワイド文字列では、コピーと連結、比較と検索、継続ポインタ付きの`wcstok`、`wcsdup`、および`wmem*`の操作が利用できます。バッファサイズと制限は`wchar_t`要素で指定します。Cロケールでは、`wcscoll`はワイドコード値を比較し、`wcwidth`は印字可能文字に対して1桁を返します。`C.UTF-8`では、`wcwidth`は結合文字と全角文字を考慮し、`wcswidth`は個々のコードポイントの幅を合計します。ゲスト`strings-probe`はガードページ境界を含む操作を検査します。[POSIX.1-2024 wchar.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/wchar.h.html)

`fwide`はストリームの向きを決定します。通常の新しいストリームでは、最初のバイトまたはワイドI/O、あるいは`fwide`の明示的な呼び出しによって設定されます。ワイドストリームは向きが決まった時点のエンコーディング`LC_CTYPE`を記憶します。`freopen`が成功すると向きがリセットされ、`open_memstream`は直ちにバイトストリームを作成します。`fgetwc`、`fgetws`、`fputwc`、`fputws`、および`ungetwc`は共有バッファリングとバイト位置`FILE`を使用します。UTF-8では、`ungetwc`は文字の全バイトを1回の操作として返し、ファイル終端での不完全な入力文字は`EILSEQ`を生じます。`fwprintf`はストリームのエンコーディングでワイド文字を出力し、`fwscanf`は同じデコーダを通じてワイド文字を読み取ります。[実装](src/ffi/stdio/wide.rs) · [ゲストテスト](tests/uchar.c)

`open_wmemstream`は成長する配列`wchar_t`へのワイド書き込みストリームを開きます。位置とサイズは要素単位で測定されます。`fflush`と`fclose`は配列のアドレスと長さと位置の小さい方を公開し、データの末尾に終端のnull要素が格納されます。末尾を越えるシークは、次の書き込みまでバッファを拡張せず、その書き込みが隙間をゼロで埋めます。`SEEK_END`は全長から数え、`fclose`が成功した後、呼び出し側は`free`を介して配列を解放します。[実装](src/ffi/stdio/memstream.rs) · [POSIX open_wmemstream](https://pubs.opengroup.org/onlinepubs/9799919799/functions/open_memstream.html)

`wprintf`、`fwprintf`、`swprintf`および`va_list`付きのそれらの変種は、バイト`printf`を持つ共通のフォーマットパーサを使用します。ワイド系はフィールド幅、文字列精度、容量、および結果を`wchar_t`で測定します。`C.UTF-8`では、ワイド`%s`はマルチバイト引数をデコードし、バイト`%lc`と`%ls`はワイド引数をUTF-8にエンコードします。バイト`%ls`の精度はバイト数を制限し、マルチバイト文字を壊さずに保ちます。引数の変換は現在の`LC_CTYPE`を使用し、ワイドストリームへの書き込みはそのストリームのエンコーディングを使用します。無効な入力シーケンスは`EILSEQ`を生じます。`swprintf`が終端のnullとともに結果を保持できない場合、負の値を返し`EOVERFLOW`を設定します。[実装](src/printf.rs) · [ゲストテスト](tests/uchar.c) · [POSIX fwprintf](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fwprintf.html)

`C.UTF-8`では、バイト`scanf`と`sscanf`は`%lc`、`%ls`と`%l[…]`を`wchar_t`にデコードします。これらのフィールドの幅は文字数を数え、バイト`%n`は読み取られたバイト数を報告します。ワイドファミリ`wscanf`は、現在の`LC_CTYPE`で`l`なしで`%c`、`%s`および`%[…]`の結果をエンコードし、`%n`でソースワイド文字を数えます。`m`修飾子は変換結果用のメモリを割り当てます。`EAGAIN`では、バイトストリームは次の読み取りのために不完全な文字プレフィックスを保持します。[実装](src/scanf.rs) · [ゲストテスト](tests/uchar.c) · [POSIX fscanf](https://man7.org/linux/man-pages/man3/fscanf.3p.html) · [POSIX fwscanf](https://man7.org/linux/man-pages/man3/fwscanf.3p.html)

<a id="переводы-gettext"></a>

<a id="gettext-translations"></a>

### gettext翻訳

`<libintl.h>`は`gettext()`、`ngettext()`、ドメインとカテゴリを持つバリアント、および明示的に渡されたロケール用の`_l`形式を提供します。たとえば、`bindtextdomain("app", "/usr/share/locale")`と`setlocale(LC_MESSAGES, "fr")`は`dgettext("app", "hello")`を介して`/usr/share/locale/fr/LC_MESSAGES/app.mo`を読み取ることができます。

ゲストlibcはGNU MOリビジョン0を両方のバイト順で読み取ります。複数形については、カタログヘッダから`Plural-Forms`規則を計算します。`bind_textdomain_codeset()`は既存のコンバータを通じて出力される翻訳のエンコーディングを選択します。メッセージが利用できない場合、関数は元の文字列を返し`errno`を保持します。翻訳カタログ名は`LC_MESSAGES`を通じて選択されます。[MO解析](src/message_catalog/mo.rs) · [libcアダプタ](src/ffi/gettext.rs) · [ゲストチェック](../tests/libintl.py)

<a id="сортировка-текста"></a>

<a id="text-sorting"></a>

## テキストのソート

ゲストCプログラムで`setlocale(LC_COLLATE, "ru_RU.UTF-8")`を呼び出します。その後、`strcoll("ёж", "ж")`は負の数を返します。`strxfrm`は同じ順序で`strcmp`のキーを生成し、`wcscoll`と`wcsxfrm`は32ビットの`wchar_t`を使用します。`_l`変種は`newlocale`からのディスクリプタを受け入れます。C/POSIXでは、バイトによる比較または`wchar_t`値による比較が保持されます。

`localedef -i order.src -f UTF-8 /tmp/example`は`sort`、`strcoll`、`strxfrm`、`wcscoll`および`wcsxfrm`用に`LC_COLLATE`をコンパイルします。`LOCPATH=/tmp LC_COLLATE=example`を介してレコードを選択するか、`newlocale`で名前を渡します。`order_start`と`order_end`内の文字列は文字の相対順序を定義します。重みは文字参照または`collating-symbol`で指定できます。各レベルについて、`forward`、`backward`および`position`がサポートされています。`IGNORE`は指定されたレベルで文字を除外し、文字列`UNDEFINED`内の重み`...`は残りの文字をエンコードされた値で順序付けます。形式は最大8レベルをサポートします。

`collating-element <ch> from "<c><h>"`宣言は、テーブル内で重みを割り当てることができる複合要素を定義します。複数の要素が一致する場合、最長のものが選択されます。逆レベルは要素の境界を保持します。単一文字の古いレコードは以前のフォーマットで読み取られます。複合要素を持つレコードは、さらにシーケンスインデックスを含みます。

重みは引用されたシーケンスとして書くことができます。`<U00DF> "<s><s>"`規則は文字ßを2つの重み`s`にマップします。逆レベルは要素内の重みの順序を保持します。`position`では、シーケンスはグループとして比較されるため、1つの複合重みと2つの別々の重みは異なるキーを生成できます。

`...`文字列は、隣接する境界の間にそのエンコーディング順で文字を挿入します。テーブルの先頭と末尾では、境界はNULと最大エンコード値です。デフォルトの重みは範囲内の各文字を区別します。任意のレベルで、共通の重み、個々の順序に対する`IGNORE`または`...`を指定できます。重みは範囲で定義された文字を参照できます。範囲は区間として格納されるため、広いUTF-8範囲でも単一のレコードを占めます。

C APIでは、`fnmatch`と`glob`はブラケット式`[[.ch.]]`と`[[=a=]]`に対して確立された`LC_COLLATE`を使用します。最初は宣言された複合要素に一致し、2番目は同じ一次重みを持つ要素を含みます。たとえば、`a`と`ä`が一次重みを共有する場合、`[[=a=]]`は両方を受け入れます。`glob`は見つかったパスを選択されたロケールでソートします。[レコード形式](src/locale_data/collation.rs) · [パターンマッチングとチェック](src/pattern/collating.rs)

インストールされたロケール`LC_COLLATE`は、BREおよびEREモードで`regcomp()`とゲスト`grep`によっても使用されます。例えば、このシーケンスが照合要素として宣言されている場合、`grep -x '[[.ch.]]' words`は文字列`ch`を選択します。`regexec()`は複合要素にまたがるグループの境界を含むバイトオフセットを返します。UTF-8ロケールでは、ドット、リテラル、およびブラケット式は文字全体を消費するため、`^ä{2}$`は文字列`ää`に一致します。`[[:alpha:]]`のようなクラスは`LC_CTYPE`を使用します。BREおよびEREでは、フラグ`REG_ICASE`とオプション`grep -i`は、ブラケットと後方参照を含め、`LC_CTYPE`からの文字単位の大文字小文字一致を適用します。

次の`order.src`は`b`を`a`の前に置き、残りの文字をエンコーディングで順序付けます。

```text
LC_COLLATE
order_start
<b>
<a>
UNDEFINED ...
order_end
END LC_COLLATE
```

Rustからは`dcpu32_collation::Russian`を使用します。モジュールはアプリケーションアロケータを使用し、共有ICU4Xテーブルとロシア語用のテーブルを含みます。ゲストCアーカイブはこのモジュールをABIアダプタにリンクし、`sort`はプロセス環境からロケールを取得します。[比較モジュール](../collation/src/lib.rs) · [libcアダプタ](examples/libc/collation.rs) · [ゲストチェック](tests/collation.c) · [Unicodeデータライセンス](../collation/UNICODE-LICENSE.txt)

<a id="форматирование-календарного-времени"></a>

<a id="calendar-time-formatting"></a>

## カレンダー時刻のフォーマット

`ru_RU.UTF-8`は曜日と月のロシア語名、日付フォーマット`%d.%m.%Y`、および24時間制の時刻を提供します。`%B`は日付の形式（「января」）を出力し、`%OB`は独立形式（「январь」）を出力します。同じデータは`nl_langinfo`を通じて利用でき、`strptime`と`getdate`で日付を解析する際に使用されます。プロファイルはカレンダーデータと数値データを定義し、UTF‑8エンコーディングを使用します。通貨データは`LC_MONETARY`を通じて別途定義されます。[LC_TIMEテーブル](src/calendar/locale.rs) · [Unicode CLDR 48](https://github.com/unicode-org/cldr/blob/release-48/common/main/ru.xml)

C関数`strftime()`は選択されたカテゴリ`LC_TIME`とユーティリティ`date`との共通フォーマッタを使用します。カレンダーフィールド、ISO週、ゾーン、および幅付き年形式をサポートします。`%z`と`%Z`は`struct tm`からゾーンオフセットと略称を読み取り、`%s`は現在のゾーンで秒を`mktime()`として計算します。成功時、結果はNULで終端されます。返される長さにはこのバイトは含まれません。結果全体がNULとともに収まらない場合、関数は`ERANGE`とともに0を返します。空の結果の場合も0を返し、NULを書き込み、`errno`を保持します。[実装](src/calendar/format.rs) · [POSIX strftime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/strftime.html)

`<wchar.h>`からの`wcsftime`は同じカレンダー指定子をワイドテンプレートに適用し、その通常文字を`wchar_t`値として保持します。容量と結果は要素単位で測定され、終端のnull要素は結果に含まれません。[POSIX wcsftime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/wcsftime.html)

`strptime(input, format, &tm)`はPOSIXロケールで文字列の先頭を解析し、最初の未読バイトへのポインタを返します。不一致の場合、関数は`NULL`を返し`tm`を保持します。完全および省略された月名と曜日名を認識し、年の幅をサポートし、完全な日付が与えられた場合は欠落した曜日と年内通日を計算します。`mktime()`の前に、文字列にゾーンが含まれず自動選択が必要な場合は`tm_isdst = -1`を設定します。`%z`は数値オフセットを`tm_gmtoff`に格納し、`%Z`は現在の`TZ`の略称を認識し、`%s`はUTCでカレンダーフィールドを埋めます。週番号指定子は番号を検証します。完全な日付を計算するには、月と日、または年内通日を渡します。[実装](src/calendar/parse.rs) · [POSIX strptime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/strptime.html)

`getdate(input)`は`DATEMSK`からのテキストファイル内で最初に一致する行を検索します。ファイルは9Pを含む通常のゲストファイルサービスを通じて開かれます。名前とリテラルは大文字小文字を区別せずに一致し、余分な空白はスキップされます。不完全なテンプレートについては、日付と時刻はゲストの現在のクロックに対して計算されます。結果は静的`struct tm`へのポインタを通じて利用でき、エラー時には関数は`NULL`を返し、`getdate_err`を1から8の値に設定します。[POSIX getdate](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getdate.html)

`asctime(&tm)` と `ctime(&seconds)` は、終端 NUL を含む共通の 26 バイトバッファに `Sun Mar 10 03:00:00 2024\n` の形式の文字列を返す。`ctime` はまずタイムスタンプをローカル時刻に変換し、これら2つの関数のいずれかへの次の成功呼び出しが文字列を上書きする。`asctime` では、正規化されたカレンダーフィールドと年 1000–9999 がサポートされる。`asctime_r(&tm, buf)` と `ctime_r(&seconds, buf)` の変種は、呼び出し元が提供する少なくとも 26 バイトのバッファに文字列を書き込み、`buf` を返す。結果がサポート範囲外の場合、関数は `EOVERFLOW` を伴って `NULL` を返し、バッファの内容を保持する。[POSIX asctime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/asctime.html) · [POSIX ctime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/ctime.html)

<a id="получение-календарной-метки"></a>

<a id="obtaining-a-calendar-timestamp"></a>

## カレンダータイムスタンプの取得

Cでは、関数`time()`と`difftime()`は`<time.h>`で宣言されています。`time(NULL)`はゲストクロックに従ってUnixエポックからの整数秒数を返します。`time_t`のアドレスが渡された場合、関数は返された値もそこに格納します。Rustでは`dcpu32_user::time::time()`を使用します。これは`Result<i64, u32>`を返します。`difftime(end, start)`はまずタイムスタンプ全体を減算し、次に結果を`double`に丸めます。したがって、個々には`double`で区別できなくなった隣接するタイムスタンプでも、1秒の差は保持されます。ボードクロックは非負の時刻を格納し、以前に記録された負のタイムスタンプはカレンダー関数と`difftime`に渡すことができます。[POSIX time](https://pubs.opengroup.org/onlinepubs/9799919799/functions/time.html) · [POSIX difftime](https://pubs.opengroup.org/onlinepubs/9799919799/functions/difftime.html)

`timespec_get(&ts, TIME_UTC)`は`clock_gettime(CLOCK_REALTIME, &ts)`と同じクロックに従って秒とナノ秒を書き込み、`TIME_UTC`を返します。サポートされていないクロックの場合、0を返し`ts`の内容を保持します。[POSIX timespec_get](https://pubs.opengroup.org/onlinepubs/9799919799/functions/timespec_get.html)

<a id="часы-posix-и-ожидание"></a>

<a id="posix-clocks-and-waiting"></a>

## POSIXクロックと待機

Rustでは`dcpu32_user::time`を使用し、Cでは`<time.h>`をインクルードします。`clock_gettime`は`CLOCK_MONOTONIC`（ボードカウンタ開始からの時間）と`CLOCK_REALTIME`（Unixエポックからの時間）をサポートします。両方について、`clock_getres`は1µsを返します。`nanosleep`は指定された期間待機します。`clock_nanosleep`は期間を受け入れるか、`TIMER_ABSTIME`を伴う場合は選択されたクロックに従う時点を受け入れます。期限が切れている場合、呼び出しは直ちに返ります。待機要求はマイクロ秒単位に切り上げられます。

```rust
use dcpu32_user::time::{nanosleep, Timespec};

nanosleep(Timespec::new(0, 10_000_000), None)?;
```

傍受されたシグナルは、`SA_RESTART` があっても `EINTR` で待機を終了させる。相対呼び出しは、ポインタまたは `Some(&mut remaining)` が渡された場合に残り時間を書き込む。絶対呼び出しはこの引数を変更しない。C では、`nanosleep` はエラー時に `-1` を返し、`errno` を設定する。`clock_nanosleep` はエラーコードを直接返す。

`<unistd.h>` からの `sleep(seconds)` は、モノトニッククロックに従って整数秒待機する。期限が切れると、0 を返す。傍受されたシグナルでは、残り時間を秒単位に切り上げて返す。この呼び出しは設定済みの期限 `alarm()` を保持する。Rust では `dcpu32_user::time::sleep` を使用する。[POSIX sleep](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sleep.html)

実効UIDが0のプロセスは`clock_settime(CLOCK_REALTIME, …)`を呼び出すことができます。カーネルは新しい値をマイクロ秒単位に切り捨て、既に保留中の絶対カレンダー期限に適用します。相対待機の期間と`CLOCK_MONOTONIC`は保持されます。変更はゲストが終了するまで有効です。

エミュレータは、`--console`モード、VT510、および対話型HGCでホスト時刻からタイマーを進めます。これらのモードでは、初期カレンダータイムスタンプはホストクロックから取得されます。再現可能な実行のために、Unixエポックからのマイクロ秒で`--rtc-us`を設定し、`tick`イベントを供給できます。明示的なパラメータのない決定論的モードでは、初期タイムスタンプはゼロです。`make -C os check`はゲストの例を実行します。[Rustテスト](src/bin/clock-probe.rs) · [Cヘッダ](include/time.h)

<a id="таймеры-процесса"></a>

<a id="process-timers"></a>

### プロセスタイマー

`timer_create()`、`timer_settime()`、`timer_gettime()`、`timer_getoverrun()`、および`timer_delete()`はCとRustから利用できます。タイマーは`CLOCK_MONOTONIC`または`CLOCK_REALTIME`を使用します。`timer_settime()`は初期期限と繰り返し間隔を受け入れ、初期期限がゼロの場合はタイマーを停止します。絶対タイマー`CLOCK_REALTIME`はカレンダークロックの調整に反応します。相対期限は単調クロックに従って数えられます。

`SIGEV_NONE` は通知を無効にする。`SIGEV_SIGNAL` は指定された `si_value` を伴う `SI_TIMER` をハンドラまたは待機中の呼び出しに配送する。タイマーレコードは `sigqueue()` とは別に予約される。通知の配送が保留中に、後続の発火は `timer_getoverrun()` カウンタを増加させ、周期の位相を保持する。デフォルトでは、`SIGALRM` はタイマー ID に等しい値で発火する。

プロセスは最大32個のタイマーを作成でき、共有プールは64個を保持します。`fork()`はタイマーなしで子プロセスを開始し、`exec()`が成功すると前のイメージのタイマーが削除されます。`SIGEV_THREAD` はプロセスごとに一つのディスパッチスレッドを使用します。スレッドはマイクロカーネルで登録済みタイマーの満了を待ち、保存された `sigev_notify_attributes` と `sigev_value` でデタッチされたコールバックスレッドを起動します。配信前に累積した満了はまとめられ、オーバーランとして数えられます。最後のスレッド通知タイマーを削除すると、待機スレッドが終了します。[コールバックのゲストチェック](tests/pthread-timer-thread.c)[ゲストクロックチェック](src/bin/clock-probe.rs) · [POSIX timer_create](https://pubs.opengroup.org/onlinepubs/9799919799/functions/timer_create.html)

<a id="процессорное-время"></a>

<a id="processor-time"></a>

### プロセッサ時間

`sysconf(_SC_CPUTIME)`、マクロ `_POSIX_CPUTIME` および `getconf _POSIX_CPUTIME` はプロセスの CPU クロックについて `202405` バージョンを報告する。実行カウンタは読み取り専用である。有効な CPU クロックに対する `clock_settime` は `EPERM` を返し、`clock_nanosleep` は `ENOTSUP` を返す。[SDK パラメータ](src/config.rs) · [POSIX clock_nanosleep](https://man7.org/linux/man-pages/man3/clock_nanosleep.3p.html)

`clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &time)` は現在のプロセスの合計 CPU 時間を読み取る。`clock_getcpuclockid(pid, &id)` は指定されたプロセスのクロックを返し、PID 0 は呼び出し元を選択する。クロックの分解能は 1 マイクロ秒である。カーネルは PID をスロット生成と照合し、スーパーユーザーまたは実効 UID が対象の実 UID または実効 UID と一致するプロセスに対して読み取りを許可する。終了したプロセスのクロックは、そのステータスが取得されるまで利用可能である。ステータス取得後、PID による要求は `ESRCH` を返し、以前のクロック ID の読み取りは `EINVAL` を返す。C 関数 `clock_getcpuclockid` はエラー番号を直接返す。[ゲストテスト](src/bin/clock-probe.rs) · [POSIX clock_getcpuclockid](https://man7.org/linux/man-pages/man3/clock_getcpuclockid.3p.html)

`timer_create` は `CLOCK_PROCESS_CPUTIME_ID` および `clock_getcpuclockid` から自身のクロックの ID を受け付ける。相対、絶対、周期的な CPU タイマーは、実行境界で時間が課金された後に検査される。スリープはそれらの期限を進めず、プロセスのために行われるカーネルおよびファイルサービスの作業は計上される。他のプロセスの利用可能なクロックに対しては、タイマー作成は `ENOTSUP` を返す。[カーネルタイマー](../kernel/src/scheduler/timers.rs) · [POSIX timer_create](https://man7.org/linux/man-pages/man3/timer_create.3p.html)

C では `<sys/times.h>` をインクルードし、`times(&usage)` を呼び出す。ここで `usage` は `struct tms` 型である。Rust では、`dcpu32_user::time::times()` はボード起動からの時間と 4 つの CPU カウンタの組を返す。`sysconf(_SC_CLK_TCK)` は 1 秒あたり 100 ティックの周波数を報告する。32 ビット符号付き `clock_t` のオーバーフロー時、呼び出しは `EOVERFLOW` を返す。[C ヘッダ](include/sys/times.h) · [POSIX times](https://pubs.opengroup.org/onlinepubs/9799919799/functions/times.html)

`<sys/resource.h>` からの `getrusage(RUSAGE_SELF, &usage)` は、`ru_utime` と `ru_stime` を介してプロセスのユーザー時間とシステム時間をマイクロ秒単位で返す。`RUSAGE_CHILDREN` は、子のステータス取得後の子の時間と、子が計上した子孫の時間を含む。`waitid(..., WNOWAIT)` は後で取得できるようステータスを保持する。`<time.h>` からの `clock()` は、`CLOCKS_PER_SEC = 1000000` の頻度で自身のカウンタの合計を返す。符号付き `clock_t` のオーバーフロー時には、`EOVERFLOW` を伴って `-1` を返す。両方のインターフェースは `dcpu32_user::time` で利用可能である。[Guest test](src/bin/clock-probe.rs) · [POSIX getrusage](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getrusage.html) · [POSIX clock](https://pubs.opengroup.org/onlinepubs/9799919799/functions/clock.html)

カーネルはタスクスイッチの境界で時間を計測する。プロセスのシステム時間には、その呼び出しに対するカーネルの処理と、POSIX サービスおよび 9P サーバーがその同期リクエストを実行する間の作業が含まれる。スリープや入力待ちはプロセッサ時間を消費しない。`fork` の後、子はゼロにされたカウンタで開始し、`exec` はそれらを保持する。終了した子の時間と、子がすでに回収した子孫の時間は、親が `WNOWAIT` なしで `waitpid` または `waitid` を介して終了ステータスを受け取ったときに親に課金される。[Kernel accounting](../kernel/src/scheduler/accounting.rs) · [Guest test](src/bin/clock-probe.rs)

<a id="замена-программы"></a>

<a id="program-replacement"></a>

## プログラム置換

`execve(path, argv, envp)` は現在のプロセスイメージを置き換え、PID を保持する。Rust ではパスはバイトスライスとして、引数と環境はバイト文字列のスライスとして与えられる。C では各文字列とポインタ配列はゼロで終端される。成功すると、新しいプログラムはレジスタ A に `argv` と `envp` を伴う `StartBlock` を受け取る。エラー時には、以前のディスクリプタのまま古いプログラムで実行が継続する。[DCPU-32 ABI](../../docs/abi.ja.md) · [Call example](src/bin/exec-probe.rs) · [Entry point example](src/bin/exec-target.rs)

POSIX サービスは、9P ボリューム上のものを含む静的 DCPU32-ELF1 イメージを受け入れる。512 KiB 以下のファイルにはサービスの起動時バッファーを使う。それより大きなファイルについては、ELF メタデータとロード可能なファイル範囲を求める。作業用ページを節約できる場合は、元のセグメントのバイト列とアラインメントを保ちながら、それらの範囲を一時イメージに詰めて配置する。イメージが起動時バッファーに収まらない場合は、一時的なプライベート匿名マッピングを使う。マイクロカーネルはマッピングを検証し、ロード可能なセグメントを新しいページにコピーする。作業用のファイルと新しいセグメント、スタック、ページテーブルが同時に使用可能なメモリーに収まる必要がある。準備に失敗した場合、サービスは一時マッピングを解放し、元のプロセスは実行を続行できる。起動には実効識別子による実行許可が必要である。UID 0 では少なくとも1つの実行ビットで十分である（マスク `0111`）。5128 バイト単位の `ARG_MAX` の合計制限には、ゼロ終端文字列と、終端ヌルポインタを伴う 32 ビットポインタの両方のベクタが含まれる。空文字列は5バイトを占める。IPC 形式はカウンタと文字列を伝達する。`fexecve` では、ページより大きいバッファはベクタ IPC を介して渡される。

<a id="поиск-программы-и-запуск-сценария"></a>

<a id="program-lookup-and-script-launch"></a>

### プログラム検索とスクリプト起動

C では、`execv`、`execvp`、`execl`、`execlp` および `execle` が利用可能である。`envp` なしの変種は `environ` から環境を取得し、[標準起動アーカイブ](#запуск-c-программы) が `main` を呼び出す前にそれを初期化する。リスト `execl`、`execlp` および `execle` では、引数を `(char *)0` ポインタで終端する。`execle` では、その後に環境ベクタへのポインタを渡す。

変種 `execvp` と `execlp` は、`PATH` に沿ってスラッシュを含まない名前を検索する。空のコンポーネントは現在のディレクトリを表し、変数が存在しない場合は `/bin:/usr/bin` が使用される。見つかった実行可能ファイルの形式が不明な場合、これらの変種は `argv[0]` の後にファイルパスと引数を伴って `/bin/sh` をロードする。スクリプトの場合は、ルートボリュームの `/bin` に `sh` を追加する。サポートされていないまたは破損した ELF は `EINVAL` を返し、イメージサイズ制限を超えると `ENOMEM` を返す。呼び出し `execve` と `posix_spawnp` は独自のロード規則を保持する。

```rust
use dcpu32_user::execvp;

execvp(b"check", Some(b"/scripts:/bin"), &[b"check", b"input.txt"], &[])?;
```

Rust では検索パスと環境は明示的に渡される。成功時、制御は新しいプログラムへ移る。`make -C os check` は両方のファイルサービスを伴って[ゲスト例](src/bin/exec-search-probe.rs)を起動する。[C ヘッダ](include/unistd.h) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/exec.html)

<a id="запуск-дочернего-процесса"></a>

<a id="launching-a-child-process"></a>

### 子プロセスの起動

`system(command)` は現在の C 環境を伴ってゲスト `/bin/sh -c --` を起動し、`waitpid` 形式でステータスを返す。待機中、プロセスは `SIGINT` および `SIGQUIT` を無視し、呼び出しスレッドは `SIGCHLD` をブロックする。シェルは元のマスクを受け取り、`SIGINT` および `SIGQUIT` に対しては無視を継承するかデフォルト処理を使用する。待機後、ライブラリは呼び出し元の状態を復元する。`system(NULL)` はコマンド `exit 0` を実行してゲストシェルが利用可能かどうかを検査する。[実装](src/ffi/command.rs) · [POSIX system](https://man7.org/linux/man-pages/man3/system.3p.html)

遅延キャンセルでは、`system()` は待機を中断し、そのシェルに `SIGKILL` を送り、シグナルが正常に配送された場合はそのステータスを回収する。ライブラリはクリーンアップハンドラを実行する前にスレッドマスクを復元する。`SIGINT` および `SIGQUIT` の元の配置は、同時 `system()` 呼び出しの最後のものによって復元される。[ゲスト検査](tests/pthread-cancel-system.c)

`dcpu32_user::spawn` および [`<spawn.h>`](include/spawn.h) は `posix_spawn` および `posix_spawnp` を提供する。ライブラリは `fork` を介してプロセスを作成し、属性とファイルアクションを適用し、次に POSIX サービスを介して `execve` を呼び出す。9P プロファイルでは、サービスは 9P2000.L サーバーを介してプログラムを読み取る。

```rust
use dcpu32_user::{spawn::{posix_spawnp, FileActions}, waitpid, O_CREAT, O_TRUNC, O_WRONLY};

let mut actions = FileActions::new();
actions.add_chdir(b"/tmp")?;
actions.add_open(1, b"output.txt", O_WRONLY | O_CREAT | O_TRUNC, 0o644)?;
let child = posix_spawnp(b"cat", Some(b"/bin"), Some(&actions), None,
                         &[b"cat", b"/input.txt"], &[])?;
let (_, status) = waitpid(child, 0)?;
```

これらは追加された順に32アクションの前に実行される。`add_open`と`add_chdir`は名前を4096バイトのバッファにコピーする。`add_close`、`add_dup2`、`add_fchdir`も利用可能である。`add_open`と`add_dup2`を追加する際、数値は`RLIMIT_NOFILE`からの現在の`OPEN_MAX`と照合される。アクション`add_close`と`add_fchdir`は非負の数値を受け取り、子プロセス内で操作が可能かどうかを確認する。`OPEN_MAX`未満で既に閉じられている数値を閉じる操作はスキップされる。`add_dup2(fd, fd)`では、`FD_CLOEXEC`が削除される。ディレクトリ変更後の相対パスは、子プロセスの新しいディレクトリから解決される。検索時、`posix_spawnp`は呼び出し元の`PATH`を使用し、デフォルトでは`/bin:/usr/bin`内を検索する。Rustでは値を明示的に渡す。Cでは、`environ`が起動アーカイブまたはプログラム自身のエントリポイントを設定する。呼び出し自体の`envp`引数が新しいイメージの環境を設定する。

サポートされるのは、実効 UID/GID のリセット、新しいグループまたはセッション、シグナルマスク、および個々のシグナルの強制リセットである。セッションがグループとともに選択された場合、`EINVAL` が返される。`POSIX_SPAWN_SETSCHEDPARAM` は継承されたポリシーの優先度を変更する。`POSIX_SPAWN_SETSCHEDULER` は最初のフラグの有無にかかわらずポリシーと優先度を設定する。マイクロカーネルは実効識別子をリセットしファイルアクションを実行する前に設定を検査する。新しい libc では、`posix_spawnattr_t` を使用する C プログラムを再ビルドすること。構造体は 16 から 24 バイトに拡大した。成功時は PID を返し、`fork` 後のセットアップまたはロード中の失敗は子をステータス 127 で終了させる。`fork` 前のエラーは C では直接返され、Rust では `Err(errno)` として返される。[POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/posix_spawn.html)

`make -C os check` を実行する。[ゲスト例](src/bin/spawn-probe.rs)では、パスは [`posix_spawnp`](src/spawn.rs) 呼び出しから子アクションを経てディスクから同じ ELF をロードするまで続く。テストは通常のサービスと 9P サービスの両方でイメージをビルドする。

<a id="запуск-файла-по-дескриптору"></a>

<a id="launching-a-file-by-descriptor"></a>

### ディスクリプタによるファイルの起動

Rust および C の `fexecve(fd, argv, envp)` は、開かれたディスクリプタが参照する ELF を起動する。ファイルは開いた後に名前変更または名前削除が可能である。ロードはディスクリプタの現在位置にかかわらずファイルの先頭から開始される。呼び出しは実効識別子による現在の実行許可を検査する。

読み取りまたは書き込み許可なしでディスクリプタを起動に使用するには、`open(path, O_EXEC | O_CLOEXEC)` を介してファイルを開く。プロセスがファイルに対する実行許可を持っていれば、他のオープンモードも実行に適している。`O_CLOEXEC` は起動成功後にこのディスクリプタを閉じる。引数と環境は単一の検査済み IPC バッファを介して渡される。[ゲストシナリオ](src/bin/exec-target.rs) · [C ヘッダ](include/unistd.h)

<a id="запуск-с-set-id"></a>

<a id="launching-with-set-id"></a>

### set-ID 付き起動

`execve` または `fexecve` の成功後、`S_ISUID` ビットは ELF 所有者から実効 UID を設定し、`S_ISGID` は ELF グループから実効 GID を設定する。新しい値は保存識別子となる。実識別子と補助グループは保持される。これは `/tmp` および root `ustar` に対して機能する。`ustar` メタデータはブートボリュームの作成者によって設定される。

`/tmp` では、ELF を書き込み所有者を割り当てた後に `chmod` を介して set-ID を設定する。非ゼロ長の書き込み成功、`ftruncate()`、`truncate()`、および通常ファイルの所有者変更は両方のビットをクリアする。`O_TRUNC` でのオープンは長さをゼロにし、モードと所有者を保持する。`chmod` では、非特権の所有者は自身の実効または補助グループのファイルに対してのみ `S_ISGID` を設定できる。実行許可とファイルモードはイメージ準備時に検査される。準備エラーは識別子を変更しないままにする。[ゲストシナリオ](../tests/exec.py) · [POSIX open](https://pubs.opengroup.org/onlinepubs/9799919799/functions/open.html)

<a id="флаги-дескриптора-и-открытого-файла"></a>

<a id="descriptor-and-open-file-flags"></a>

## ディスクリプタおよびオープンファイルフラグ

`FD_CLOEXEC` は `execve` の成功時にディスクリプタを閉じる。`FD_CLOFORK` は `fork` 時にディスクリプタを子のテーブルから除外する。`execve` 後に残るディスクリプタについては、`FD_CLOFORK` フラグが保持される。`open`、`pipe2` および `dup3` は `O_CLOEXEC` および `O_CLOFORK` を介して作成時にこれらのフラグを直ちに設定できる。

Rust の `fcntl(fd, F_GETFD, 0)` はディスクリプタフラグを読み取り、`F_SETFD` はそれらを変更する。`F_GETFL` はアクセスモードと `O_NONBLOCK` を返し、`F_SETFL` はこのオープン記述へのすべての参照に対して `O_NONBLOCK` を変更する。変更は `dup` 後および親子間で可視である。C では、`F_GETFD` および `F_GETFL` に対して第 3 引数は存在しない。

`F_DUPFD`、`F_DUPFD_CLOEXEC` および `F_DUPFD_CLOFORK` は、与えられた番号以上の最初の空き番号を占有する。別の番号への `dup` および `dup2` はフラグをクリアしたディスクリプタを作成し、`dup2(fd, fd)` はそれらを保持する。範囲ロックコマンドはまだ利用可能でない。[テーブル実装](src/descriptors.rs) · [C 宣言](include/fcntl.h)

<a id="каналы-между-процессами"></a>

<a id="pipes-between-processes"></a>

## プロセス間のパイプ

Rust では `dcpu32_user::pipe()` は `(read_fd, write_fd)` ディスクリプタの組を返す。C では `pipe(fds)` は同じ順序で配列を埋める。両端は `fork` を介して継承され、`dup2` を介してリダイレクトされ、`close` を介してまたはプロセス終了時に閉じられる。両方のプロセスで未使用のコピーを閉じ、最後のデータ部分の後にリーダーが EOF を見るようにする。[stdout リダイレクト例](src/bin/pipe-probe.rs)

パイプは書き込み順にバイトを転送する。デフォルトでは、空のパイプの読み取りはデータまたは最後のライターのクローズを待ち、書き込みは空きを待つ。`pipe2(O_NONBLOCK)` は両端で非ブロッキングモードを有効にする。ライターが開いている状態でパイプが空の場合、読み取りは `EAGAIN` を返す。512 バイト以下の書き込みは完全に配置されるか `EAGAIN` を返す。より大きな書き込みはデータの一部を受け付けることがある。最後のライターが閉じた後、空になったパイプの読み取りは、非ブロッキングモードを含めて EOF を返す。

現在のプロファイルはパイプあたり 4096 バイトを割り当て、最大 16 個のパイプをサポートする。リーダーのないパイプへの非ゼロ長の書き込みは、ライターに `SIGPIPE` を送る。デフォルトではプロセスは終了する。無視、ブロック、またはハンドラからの通常の復帰の場合、書き込みは `EPIPE` を返す。名前付きパイプは tmpfs 上および 9P を介した exFAT 上で `mkfifo` または `mkfifoat` を介して作成される。キューの内容は POSIX サービスのメモリに存在する。コンソールでは、`O_NONBLOCK` は未完了の行を保持しつつ入力のポーリングを可能にする。通常ファイルではフラグはオープン記述に格納され、PIO を介した読み取りは同期的に実行される。

<a id="сборка-c-библиотеки"></a>

<a id="building-the-c-library"></a>

## C ライブラリのビルド

リポジトリのルートから実行する

```sh
export RUSTC="$PWD/target/rustc-dcpu32/x86_64-unknown-linux-gnu/stage1/bin/rustc"
cargo build --manifest-path os/Cargo.toml --locked --release \
    --target dcpu32-unknown-none-elf --target-dir target/os \
    -p dcpu32-user --example dcpu32c
```

C ヘッダは `os/user/include` にある。アーカイブ `target/os/dcpu32-unknown-none-elf/release/examples/libdcpu32c.a` は `open`、`read`、`write`、`pread`、`pwrite`、`lseek`、`stat`、`fstat`、`ftruncate`、`unlink`、`link`、`rename`、`posix_getdents`、`chdir`、`fchdir`、`getcwd`、`getpid`、`fork`、`exec` ファミリ、`wait`、`waitpid`、`_exit`、`dup`、`dup2`、`dup3`、`fcntl`、`close`、`pipe`、`pipe2`、`tcgetattr`、`tcsetattr` および `errno` マクロを含む。ネイティブプロシージャはカーネルにアクセスせずに TP レジスタからセルのアドレスを取得する。sysroot からの `dcpu32-ld` はプログラムをこのアーカイブとリンクする。[スレッドブロックと初期スタック](../../docs/abi.ja.md#6-начало-исполнения)

`pread(fd, buf, count, offset)` および `pwrite(fd, buf, count, offset)` はバイト単位の明示的な符号付きオフセット `off_t` を使用する。オープン記述の位置は、`dup` および `fork` 後のディスクリプタコピーを含めて保持される。`pwrite` では、`O_APPEND` が設定されていても渡されたオフセットが選択される。パイプおよびコンソールは位置指定入出力で `ESPIPE` を返す。サービスはバッファ全体を単一の IPC 要求で転送し、4096 バイトのブロックで処理する。短い結果は、例えば読み取り時のファイル末尾や書き込み時のサイズ制限到達時に起こり得る。[Rust クライアント](src/client.rs) · [C インターフェース](include/unistd.h) · [ゲスト検査](src/bin/uio-probe.rs)

通常ファイルとの遅延作業のために、Rust コードは `file_io::FileIoPin::from_fd(fd)` を取得できる。参照は POSIX サービスに属し、`close(fd)` 後および番号の再利用後も元のオープン記述を指し続ける。メソッド `read_at`、`write_at` および `sync` は、マウントされた 9P サーバーを含む通常ファイルパスを使用する。書き込みは `O_APPEND` を考慮し、読み取りは共有ファイルポインタを変更しない。プロセスあたり 8 個の参照が利用可能である。参照はオブジェクトの破棄時、`exec` 時、またはプロセス終了時に解放される。`fork` 後の子プロセスは自身の参照テーブルを受け取る。[Rust API](src/file_io.rs) · [ゲスト検査](src/bin/file-probe.rs)

ゲスト Rust モジュール `aio` は、アプリケーションのバックグラウンドスレッドで通常ファイルの読み取り、書き込み、同期要求を実行します。アプリケーションの通常スレッドからその関数を呼び出します。空いていない非ゼロのキーを `submit` に渡し、`wait` で結果を待つか `status` で確認し、その後 `take` で結果を収集します。要求が完了するまで、アプリケーションはバッファを割り当てたままにします。読み取りバッファはワーカースレッドからのみアクセス可能であり、書き込みバッファの内容は変更されません。キューは、結果がまだ収集されていない完了済みの要求も数えて、8 件の要求を保持します。`cancel` は I/O が始まる前に要求をキャンセルします。`wait` のタイムアウトは単調クロックで計測されます。[キューとワーカースレッド](src/aio.rs) · [ゲスト側チェック](src/bin/file-probe.rs)

`write(fd, buf, count)` では、非ゼロのサイズは呼び出し全体にわたって読み取り可能なバッファを必要とします。`count == 0` ではヌルポインタが許されます。ライブラリはバイト列を IPC レジスタにコピーします。サーバーは内容のみを受け取ります。エラー時には `write` が `-1` を返し、`errno` を設定します。クライアントが任意のアクセス不能なページにアクセスすると、ユーザー例外が発生します。

C では、ヘッダ `<aio.h>` が通常ファイル用の `aio_read`、`aio_write`、`aio_fsync`、`aio_suspend`、`aio_error`、`aio_return`、`aio_cancel`、`lio_listio` を提供します。`aiocb` には優先度 `0` と通知 `SIGEV_NONE` または `SIGEV_SIGNAL` を設定します。完了後、`aio_error` で操作のエラーを取得し、その後 `aio_return` で一度だけ結果を収集します。操作自体のエラーは `aio_error` から直接返されます。`aio_cancel` は、まだ開始されていない要求をアドレス `aiocb` で、またはディスクリプタ全体としてキャンセルします。要求は、ディスクリプタ番号が再利用された後も、そのオープンファイル記述を参照し続けます。[ヘッダ](include/aio.h) · [C の例](tests/aio.c)

`sysconf(_SC_ASYNCHRONOUS_IO)`は`202405`を返す。キューとリストの制限は`_SC_AIO_MAX`と`_SC_AIO_LISTIO_MAX`を介して利用可能である。`_SC_AIO_PRIO_DELTA_MAX`はゼロに等しい。`_PC_ASYNC_IO`を伴う`pathconf`と`fpathconf`は、AIOをサポートする通常ファイルに対して`1`を返す。パイプとデバイスの場合、Cは`errno`を保持しつつ`-1`を返す。

`aio_suspend` は保留中のキャンセルを確認し、マイクロカーネル内でキャンセル可能な待機を使用します。待機中のスレッドがキャンセルされると、I/O 操作は継続し、その結果は `aio_error` と `aio_return` で引き続き取得できます。アプリケーションは操作が完了するまでバッファを保持します。[ゲスト側チェック](tests/pthread-cancel-aio.c)

`lio_listio` は最大 8 個の要素を受け付けます。`LIO_WAIT` は受け付けたリスト内のすべての操作を待機し、`LIO_NOWAIT` はエンキュー後に制御を返します。個々の操作のエラーは `aio_error` で取得でき、残りの要求は継続します。リスト用の空きスロットが不足している場合、関数は要求をエンキューする前に `EAGAIN` を返します。[C バッチテスト](tests/aio.c)

`lio_listio(LIO_WAIT)` はリストをキューに入れる前に遅延キャンセルを確認します。待機中のスレッドがキャンセルされると、すでに受け付けられた操作は継続し、リストの内部スロットはそれらが完了した後に解放されます。アプリケーションは各要求が完了するまで制御ブロックとバッファを保持します。[パケットキャンセルの繰り返しチェック](tests/pthread-cancel-aio.c)

`SIGEV_SIGNAL` は結果を公開した後、要求がキャンセルされた場合も含めて、コード `SI_ASYNCIO` と値 `sigev_value` を伴う指定されたシグナルを配送します。`SIGEV_THREAD` は別のデタッチされたスレッドで同じ値を使って関数を呼び出します。スレッド属性は要求が受け付けられたときにコピーされます。アプリケーションがスタックを提供する場合、そのスタックはスレッドが終了するまでそのスレッド専用に利用可能でなければなりません。通知スレッドでは、ブロック可能なすべてのシグナルがブロックされます。

`LIO_NOWAIT` では、追加のシグナルまたはリスト全体の関数を指定できます。通知はそのすべての操作が完了した後に到着します。シグナルキューのスロットまたはスレッドは受け付け時に予約されます。リソースが枯渇している場合、呼び出しは `EAGAIN` を返します。[配送テスト](tests/aio.c)

[C ABI チェック](tests/check-c-abi.sh) は ILP32 向けにヘッダーの宣言をコンパイルする。続いて DCPU-32 のアセンブリプログラムがアーカイブ中のシンボルを呼び出す。終了コード 71 での子プロセスの終了、失敗 `posix_spawn` 時のステータス 127、存在しないファイルに対して `execve` を呼び出した場合の `ENOENT`、`pipe` を介したデータ交換、ディスクリプタの再割り当て、および残っているコンソール参照からの出力を確認する。

同じチェックが各Cプログラムを通常プロファイルと9Pプロファイルの両方で`tests/pthread-*.c`実行する。これらのテストにはLLVM 23.1.6ツールチェーンのClangが必要である（パスは`CLANG`で設定できる）。Clangは通常、ARM向けのILP32データモデルで中間LLVM IRを生成する。`datum`または`union sigval`を値渡しするプログラムは`wasm32`フロントエンドを使用し、DCPU-32規約に従って`byval`引数を生成する。どちらの場合も、DCPU-32バックエンドを伴う`llc`がゲストオブジェクトコードを生成する。

ゲスト `<stdatomic.h>` は C17 のアトミック型と操作を提供します。Clang の場合、ゲストヘッダディレクトリで十分です。サイズ 1、2、4 バイトのオブジェクトに対する操作はロックなしで実行されます。64 ビットのオブジェクトに対しては、`atomic_is_lock_free` は false を返します。バックエンドはまだ 64 ビットの `atomic_fetch_add` をサポートしていません。`atomic_flag` 用の関数とメモリバリアもそのアドレスで利用可能です。ゲストテストは、バイトフラグ、16 ビットの比較交換、および pthread 間で共有される 32 ビットのカウンタを確認します。[C の例](tests/atomic.c) · [C ABI 実装](src/ffi/atomic.rs)

<a id="запуск-c-программы"></a>

<a id="running-a-c-program"></a>

### C プログラムの実行

`int main(int argc, char *argv[])`または`int main(void)`を定義する。起動アーカイブは`_start`をエクスポートし、ブートブロックから引数を渡し、`main`を呼び出す前に`environ`を設定する。OSイメージから直接起動されたタスクの場合、`argc`はゼロであり、両方のベクタには単一のヌルポインタが含まれる。`main`からの復帰時、起動アーカイブはその結果を`exit`に渡す。[起動ブロックABI](../../docs/abi.ja.md#6-начало-исполнения)

```sh
make -C os c-runtime
runtime=target/os/dcpu32-unknown-none-elf/release/examples
dcpu32-ld --gc-sections -o app.elf main.o \
    "$runtime/libdcpu32crt.rlib" "$runtime/libdcpu32c.a"
```

ビルドは[toolsガイド](../../tools/rustc-dcpu32/README.ja.md)で説明されているゲストrustcを使用する。そのsysrootから`dcpu32-ld`へのパスを指定し、DCPU-32形式の`main.o`オブジェクトを渡す。プログラム自身が定義するエントリポイントの場合、`libdcpu32c.a`アーカイブで十分である。ヘッダはILP32モードでチェックされる。CからDCPU-32を生成するネイティブClangフロントエンドは別途のタスクとして残っている。

```c
#include <stdlib.h>

int main(int argc, char *argv[]) {
    return argc > 0 && argv[0] && getenv("PATH") ? EXIT_SUCCESS : EXIT_FAILURE;
}
```

`getenv` は現在の環境内の値へのポインタ、または名前が存在しない場合はヌルポインタを返します。`atexit` は最大 32 個の呼び出しを登録します。`exit` はそれらを逆順で呼び出し、終了中に登録されたハンドラも含め、その後スレッドバッファをフラッシュします。`_Exit` と `_exit` はプロセスを直ちに終了します。[C ヘッダ](include/stdlib.h) · [POSIX atexit](https://pubs.opengroup.org/onlinepubs/9799919799/functions/atexit.html)

`<stdlib.h>`からの`abort()`は、シグナルがブロックされていてもマイクロカーネルを介して`SIGABRT`を配信する。シグナルが無視されるかハンドラが復帰した場合、プロセスはステータス`waitpid`の理由`SIGABRT`で終了する。Abortは`atexit`ハンドラをスキップし、バッファされた出力を未書き込みのまま残す。Rustでは、呼び出しは`dcpu32_user::ffi::abort()`として利用可能である。[実装](src/ffi/termination.rs) · [POSIX abort](https://pubs.opengroup.org/onlinepubs/9799919799/functions/abort.html)

`<assert.h>`からの`assert(expression)`はスカラー式を一度評価する。結果が偽の場合、マクロは式、ファイル、行、関数名を`stderr`に出力し、次に`abort()`を呼び出す。ヘッダの各インクルードは`NDEBUG`の現在の定義に従う。`NDEBUG`が定義されている場合、式はその副作用とともにスキップされる。[Cヘッダ](include/assert.h) · [POSIX assert](https://pubs.opengroup.org/onlinepubs/9799919799/functions/assert.html)

プロセスのすべてのスレッドは `atexit` と `at_quick_exit` を介してハンドラを登録できます。終了の種類ごとに独自のテーブルがあります。通常の `fork` は登録されたハンドラを子プロセスにコピーします。

`at_quick_exit()`は`quick_exit()`用のハンドラを最大32個登録する。それらは逆順に呼び出される。ハンドラが新しいエントリを追加した場合、それが次に実行される。次に`quick_exit(status)`がステータスを`_Exit(status)`に渡し、`stdio`バッファを未書き込みのまま残す。通常の`exit()`は自身の`atexit`リストを使用する。[Cヘッダ](include/stdlib.h) · [POSIX quick_exit](https://pubs.opengroup.org/onlinepubs/9799919799/functions/quick_exit.html)

`<stdlib.h>`からの`strtol`、`strtoul`、`strtoll`、`strtoull`はCロケールで文字列の整数プレフィックスを読み取る。`long`は32ビットを占め、`long long`は64である。基数0は10進表記、8進用の先頭`0`、16進用の`0x`を認識する。基数は2から36まで明示的に設定できる。`endptr`は最初の未読バイトを指し、数値0と数字の不在を区別できるようにする。範囲外の場合は制限値を返し、`errno`を`ERANGE`に設定する。`atoi`、`atol`、`atoll`は、呼び出し元が既に型に収まると分かっている10進値に適している。[ヘッダ](include/stdlib.h) · [POSIX strtol](https://pubs.opengroup.org/onlinepubs/9799919799/functions/strtol.html) · [POSIX strtoul](https://pubs.opengroup.org/onlinepubs/9799919799/functions/strtoul.html)

`<wchar.h>` の `wcstol`、`wcstoll`、`wcstoul`、`wcstoull` は `wchar_t` 文字列に対して同じ解析を使用します。ポインタ `endptr` は、最初の未読ワイド文字のアドレス、または数字がなかった場合は文字列の先頭を受け取ります。[C ヘッダー](include/wchar.h) · [POSIX wcstol](https://pubs.opengroup.org/onlinepubs/9799919799/functions/wcstol.html) · [POSIX wcstoul](https://pubs.opengroup.org/onlinepubs/9799919799/functions/wcstoul.html)

`<stdlib.h>` の `a64l()` と `l64a()` は、32 ビットの数値を基数 64 の文字列に変換し、またその逆を行います。最下位桁が先頭に来ます。たとえば、`l64a(64)` は `"./"` を返します。`a64l()` は最大 6 文字を読み取ります。次に `l64a()` を呼び出すと、共有バッファが上書きされます。`atof()` は、終端ポインタを null にして `strtod()` と同じ解析を使用します。[POSIX a64l](https://pubs.opengroup.org/onlinepubs/9799919799/functions/a64l.html) · [POSIX atof](https://pubs.opengroup.org/onlinepubs/9799919799/functions/atof.html)

`rand()` はゼロから `RAND_MAX` までの値（2147483647）を返します。`srand(seed)` はシーケンスを再開します。デフォルトでは、シードは 1 です。同じプロセスのスレッドはシーケンスを共有し、`fork()` 後の子プロセスは独自のコピーを継続します。この生成器は再現可能な計算を目的としています。[ゲストテスト](tests/random.c)

`random` と `srandom` への呼び出しは、初期値 1 を持つ別の生成器を使用します。`initstate` は渡された配列のサイズによってアルゴリズムを選択し、それを 8、32、64、128、または 256 バイトに切り捨てます。`setstate` は前の配列を返し、保存された位置から選択された配列でシーケンスを継続します。配列がアクティブな間、アプリケーションはそれを書き込み可能に保ち、その内容の制御をライブラリに渡します。[ゲスト側チェック](tests/random.c)

XSI の `drand48` ファミリは、別個の 48 ビット線形合同法生成器を使用します。`drand48` は 0 を含み 1 を含まない範囲の小数を返し、`lrand48` は非負の 31 ビット整数を、`mrand48` は符号付き 32 ビット整数を返します。独立した系列には、最下位ワードから始まる 3 つの 16 ビットワードからなる独自の配列を伴う `erand48`、`nrand48`、`jrand48` を使用してください。`lcong48` は両方のグループの乗数と増分を変更します。`srand48` と `seed48` は標準の係数を復元します。[XSI 仕様](https://pubs.opengroup.org/onlinepubs/9799919799/functions/drand48.html)

`crypt()`、`setkey()`、`encrypt()` は XSI Encryption との互換性を提供する。`crypt()` はパスワードの先頭 8 バイトとソルトの先頭 2 文字から従来の DES ハッシュを計算し、静的バッファにある 13 文字の文字列を返す。`setkey()` は `encrypt()` に対してプロセス専用の鍵を設定する。後者は、値が 0 または 1 の 64 バイトをその場で変換する。フラグ 0 は暗号化、フラグ 1 は復号に使用する。`sysconf(_SC_XOPEN_CRYPT)` は 1 を返す。[ゲストの C ABI テスト](tests/legacy-crypt.c)

`<stdint.h>` は正確な整数型、最小整数型、高速整数型、それらの限界、および定数マクロを定義します。DCPU-32 ABI では、`intptr_t` と `uintptr_t` は 32 ビットを占め、`intmax_t` と `uintmax_t` は 64 です。32 ビットまでの高速型はマシンワードを使用します。`<inttypes.h>` は書式マクロ `PRI*` と `SCN*`、`imaxdiv` を介した剰余付き除算、およびバイト変換とワイド変換 `intmax_t` と `uintmax_t` を提供します。[POSIX inttypes.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/inttypes.h.html)

`<endian.h>` は `BYTE_ORDER == LITTLE_ENDIAN` を定義し、`htobe16/32/64`、`be16/32/64toh`、`htole16/32/64`、`le16/32/64toh` を提供します。マクロは引数を一度だけ評価し、対応する幅の符号なし値を返します。例えば、`htobe32(0x01020304)` はメモリにバイト `01 02 03 04` として格納される値を生成します。[C ヘッダ](include/endian.h) · [POSIX endian.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/endian.h.html)

`<unistd.h>` の `swab(src, dest, nbytes)` は、完全なバイトペアを重複しないバッファにコピーし、各ペアのバイトを入れ替えます。整列されていないアドレスも許可されます。長さが奇数の場合、最後の宛先バイトは変更されません。長さが 2 未満の場合、呼び出しは直ちに戻ります。`<strings.h>` の `ffs`、`ffsl`、`ffsll` は、1 から数えて最下位のセットビットの番号を返し、引数がゼロの場合は 0 を返します。[POSIX swab](https://pubs.opengroup.org/onlinepubs/9799919799/functions/swab.html) · [POSIX ffs](https://pubs.opengroup.org/onlinepubs/9799919799/functions/ffs.html)

`<stddef.h>` は共通型 `size_t`、`ptrdiff_t`、`wchar_t`、`max_align_t`、および `NULL` と `offsetof` を定義します。DCPU-32 ABI における最大の基本アラインメントは 8 バイトです。マクロ `<stdbool.h>`、`<stdalign.h>`、`<stdnoreturn.h>` が利用可能です。`<stdlib.h>` では、`abs` ファミリは剰余を返し、`div`、`ldiv`、`lldiv` はゼロ方向に丸められた商と剰余を返します。[DCPU-32 ABI](../../docs/abi.ja.md) · [POSIX stddef.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/stddef.h.html)

`<libgen.h>` の `basename` と `dirname` は、最後の構成要素またはそのディレクトリを抽出します。これらの関数はパスバイトを操作し、入力バッファを変更する場合があり、空文字列または null ポインタの場合は `.` を返します。`//` を含め、スラッシュのみで構成されるパスは `/` を生成します。解析では内部の区切り文字と `..` 構成要素が保持され、ファイルシステムへのアクセスは不要です。[パス解析](src/path_component.rs) · [POSIX dirname](https://pubs.opengroup.org/onlinepubs/9799919799/functions/dirname.html)

`<math.h>` では、NaN、無限大、非正規化値、ゼロの符号を含め、`float`、`double`、`long double` の分類と比較が利用できます。たとえば、`isunordered(x, y)` は少なくとも 1 つの引数が NaN かどうかを確認します。ヘッダーは `float_t`、`double_t`、`NAN`、`INFINITY`、`HUGE_VAL*` も定義します。XSI 版は、型 `double` の 18 個の数学定数（たとえば `M_PI`）と、その型 `long double` の変種（`M_PIl`）を提供します。ちょうど 1 つの引数が NaN の場合、`fmin` と `fmax` は数値引数を返します。2 つとも NaN の場合、結果は NaN です。3 つの形式すべてで、`fmin`、`fmax`、`fabs`、`copysign`、`ceil`、`floor`、`trunc`、`round` が対応する接尾辞付きで利用できます。`frexp`、`frexpf`、`frexpl` は数値を正規化された仮数部と 2 のべき乗に分解します。たとえば、−12 の場合、結果は −0,75 で、指数は 4 です。`modf`、`modff`、`modfl` はポインタ経由で整数部を格納し、同じ符号の小数部を返します。−∞ の場合、整数部は −∞ で、小数部は −0 です。たとえば、`round(-2.5)` は −3 を返し、`trunc(-2.5)` は −2 を返します。[丸め関数のゲストテスト](tests/math-round.c)。[ヘッダー](include/math.h) · [ゲストチェック](tests/float-limits.c)

`ldexp`、`scalbn`、`scalbln` は数値に 2 の整数べきを掛けます。3 つの型それぞれに対して変種が利用可能です。ゲスト libc は非正規化結果を結果形式で一度だけ丸めます。オーバーフロー時には元の符号を持つ無限大が返され、`errno = ERANGE` が設定されます。精度の損失時には、丸め後の結果が非正規化のままであるかゼロになる場合、ライブラリは `ERANGE` も設定します。[ゲスト側チェック](tests/math-round.c) · [POSIX scalbn](https://pubs.opengroup.org/onlinepubs/9799919799/functions/scalbn.html)

`nextafter` と `nexttoward` は、指定された方向で最も近い表現可能な数値を返します。引数が等しい場合、関数は結果形式で第 2 引数を返し、ゼロの符号を保持します。`nexttowardf` は方向を `long double` とまったく同じように比較するため、`float` に丸めたときに一致する値を区別します。非正規化数への遷移、ゼロへの遷移、または有限数から無限大への遷移は `ERANGE` を報告します。[ゲスト側チェック](tests/math-round.c) · [POSIX nextafter](https://pubs.opengroup.org/onlinepubs/9799919799/functions/nextafter.html)

`fmod`では、剰余は被除数の符号を持つ。`remainder`と`remquo`は、最も近い整数商に対する剰余を計算し、中間点では偶数商を選ぶ。`remquo`はさらに、商の絶対値の下位3ビットをその符号とともに返す。3つの形式すべてで、剰余は非正規化値を含めて正確に計算される。両方の引数が数値の場合、ゼロ除算と無限大の被除数はNaNを生じ、`EDOM`を設定する。NaNの引数では、関数は`EDOM`を設定せずにNaNを返す。[ゲストチェック](tests/math-round.c) · [POSIX remquo](https://pubs.opengroup.org/onlinepubs/9799919799/functions/remquo.html)

`sqrt`系の関数は平方根を計算し、ゼロの符号を保持する。−0より小さい負の引数はNaNを生じ、`EDOM`を設定する。`fma`系の関数は、積と和を1回の丸めで計算する。無効な演算は`EDOM`を設定し、有限の結果のオーバーフローは`ERANGE`を設定する。どちらの系統もゲストのRust sysrootのソフトウェア演算を使用し、C ABIのエラーはlibcによって処理される。[ゲストチェック](tests/math-round.c) · [POSIX fma](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fma.html)

`exp`、`exp2`、`expm1`系の関数は指数関数を計算する。`log`、`log2`、`log10`、`log1p`は対数を計算する。`expm1`と`log1p`は、非正規化入力を含め、ゼロ付近での精度を保持する。対数の極は負の無限大を返し、`ERANGE`を設定する。定義域外の引数はNaNを生じ、`EDOM`を設定する。指数関数はオーバーフロー時に`ERANGE`を設定し、`exp`と`exp2`はさらに、結果がゼロに丸められる際の結果の損失を報告する。[ゲストチェック](tests/math-round.c) · [POSIX exp](https://pubs.opengroup.org/onlinepubs/9799919799/functions/exp.html) · [POSIX log1p](https://pubs.opengroup.org/onlinepubs/9799919799/functions/log1p.html)

`pow`系の関数は数を累乗し、奇数の整数指数に対して符号を保持する。負の有限の底と分数の指数に対して、関数は`EDOM`を報告する。ゼロの底と負の有限の指数、オーバーフロー、および非ゼロの結果がゼロに丸められる場合は`ERANGE`を報告する。`cbrt`は負の引数をサポートし、`hypot`は中間値のスケーリングを行って斜辺の長さを計算する。[ゲストチェック](tests/math-round.c) · [POSIX pow](https://pubs.opengroup.org/onlinepubs/9799919799/functions/pow.html) · [POSIX hypot](https://pubs.opengroup.org/onlinepubs/9799919799/functions/hypot.html)

`sin`、`cos`、`tan`、`asin`、`acos`、`atan`、`atan2`系の関数はラジアン単位の角度を扱う。`atan2(y, x)`は両方の引数の符号から象限を決定し、ゼロの符号も含める。`sin`、`cos`、`tan`では、無限大の引数はNaNを生じ、`EDOM`を設定する。`asin`と`acos`は、引数が区間[−1, 1]の外にある場合に同じエラーを報告する。有限の引数に対して`atan2`が非ゼロの角度をゼロに丸める場合、関数はその符号を保持し、`ERANGE`を報告する。[ゲストチェック](tests/math-round.c) · [POSIX atan2](https://pubs.opengroup.org/onlinepubs/9799919799/functions/atan2.html)

双曲線関数`sinh`、`cosh`、`tanh`、`asinh`、`acosh`、`atanh`は3つの形式すべてで利用可能である。`sinh`または`cosh`のオーバーフローは`ERANGE`を設定する。`acosh`では、1未満の値はNaNを生じ、`EDOM`を設定する。`atanh`では、±1の引数は対応する符号の無限大を生じ、`ERANGE`を設定し、[−1, 1]の外の値はNaNを生じ、`EDOM`を設定する。[ゲストチェック](tests/math-round.c) · [POSIX atanh](https://pubs.opengroup.org/onlinepubs/9799919799/functions/atanh.html)

固定モードでは、DCPU-32の関数`rint`、`nearbyint`、`lrint`、`llrint`は最も近い整数に丸め、同値の場合は偶数を選ぶ。`lround`と`llround`は同値の場合にゼロから遠い方の整数を選ぶ。整数系の関数は、丸められた結果を32ビットの`long`または64ビットの`long long`の範囲と照合する。範囲外、NaN、無限大は`EDOM`を設定する。[ゲストチェック](tests/math-round.c) · [POSIX lrint](https://pubs.opengroup.org/onlinepubs/9799919799/functions/lrint.html)

[<fenv.h>](include/fenv.h) は現在の浮動小数点ソフトウェア環境を記述します。`FE_TONEAREST` は最近接偶数への丸めを意味します。`fegetenv()` と `feholdexcept()` はスナップショットを保存し、`fesetenv()` と `feupdateenv()` はスナップショットまたは `FE_DFL_ENV` を受け入れます。DCPU-32 の演算は観測可能な例外フラグなしで実行されるため、`FE_ALL_EXCEPT` は 0 と等しくなります。`fesetround()` は他の丸め方向に対してエラーを報告します。[ゲストチェック](tests/fenv.c) · [POSIX fenv.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/fenv.h.html)

`ilogb`と`logb`系の関数は、正規化された非正規化数の指数を含め、2進指数を抽出する。ゼロに対して、`logb`は負の無限大を返し、`ERANGE`を設定する。ゼロ、NaN、無限大に対して`ilogb`は`EDOM`を報告し、それぞれ`FP_ILOGB0`、`FP_ILOGBNAN`、`INT_MAX`を返す。`fdim`系の関数は正の差または+0を返し、NaNを通過させ、有限数の差がオーバーフローする場合に`ERANGE`を設定する。[ゲストチェック](tests/math-round.c) · [POSIX ilogb](https://pubs.opengroup.org/onlinepubs/9799919799/functions/ilogb.html)

`erf`と`erfc`系の関数は誤差関数とその補関数を計算する。`erfc`では、別のアルゴリズムが小さな正の裾の値を保持する。有限の引数がゼロに丸められた結果を生じる場合、`erfc`は`ERANGE`を報告する。`tgamma`系の関数はガンマ関数を計算する。負の整数と−∞はNaNを生じ、`EDOM`を設定する。ゼロは元の符号の無限大を生じ、`ERANGE`を設定する。同じエラーコードがオーバーフロー時と、非ゼロの結果がゼロに丸められる場合に使用される。[ゲストチェック](tests/math-round.c) · [POSIX erfc](https://pubs.opengroup.org/onlinepubs/9799919799/functions/erfc.html) · [POSIX tgamma](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tgamma.html)

`lgamma`系の関数はガンマ関数の絶対値の対数を直接計算し、ガンマ関数の符号をXSIオブジェクト`signgam`に書き込む。符号を特定の呼び出しに関連付けるため、アプリケーションは`lgamma`への呼び出しと`signgam`の読み取りを同期させる。極とオーバーフローは`ERANGE`を報告する。`nan`、`nanf`、`nanl`は、対応する数値解析関数と同様に、固定のペイロードを持つquiet NaNを返す。[ゲストチェック](tests/math-round.c) · [POSIX lgamma](https://pubs.opengroup.org/onlinepubs/9799919799/functions/lgamma.html) · [POSIX nan](https://pubs.opengroup.org/onlinepubs/9799919799/functions/nan.html)

`<math.h>` の `j0`、`j1`、`jn`、`y0`、`y1`、`yn` は、`double` 形式で XSI ベッセル関数を計算します。計算は Rust ソフトウェア `libm` によって実行されます。第 2 種関数は、負の引数に対して `EDOM` を、ゼロの極で `ERANGE` を報告します。[ゲストチェック](tests/math-bessel.c)

`<complex.h>`では、コンストラクタ`CMPLX*`とファミリ`creal`、`cimag`、`cabs`、`carg`、`conj`、`cproj`、`csqrt`、`cexp`、`clog`が、ゲストC ABIの`float`、`double`、`long double`で利用可能である。`csqrt`と`clog`は主枝を返し、虚数ゼロの符号によってカットの側を区別する。同じ3つの型に対して、直接三角関数`ccos`、`csin`、`ctan`と双曲線関数`ccosh`、`csinh`、`ctanh`も利用可能である。逆関数`cacos`、`casin`、`catan`、`cacosh`、`casinh`、`catanh`は主枝を返し、カット上のゼロの符号を考慮する。`cpow`ファミリは、負の実軸に沿って底をカットした複素累乗の主枝を使用する。非常に大きな指数では、底の対数の丸め誤差が結果の位相を著しく変化させ得る。[ゲストチェック](tests/math-complex.c)

引数の型によって数学関数の変種を選択するには`<tgmath.h>`をインクルードする。例えば、`sqrt(4.0f)`は`sqrtf`を呼び出し、`sqrt(CMPLXF(-4, 0))`は`csqrtf`を呼び出す。整数の引数は`double`として扱われ、`nexttoward`では選択は最初の引数のみによって決定される。[ヘッダ](include/tgmath.h) · [ゲストチェック](tests/math-tgmath.c)

`<float.h>` を通じて、アプリケーションはゲスト型の精度と範囲を取得できます。値を後で復元できる 10 進表記には、`float` と `DBL_DECIMAL_DIG` には `FLT_DECIMAL_DIG`（9 桁）を、他の 2 つの型には `LDBL_DECIMAL_DIG`（17 桁）を使用してください。[ヘッダー](include/float.h) · [数値表現のゲストチェック](tests/float-limits.c)

`strtof`、`strtod`、`strtold`、`wcstof`、`wcstod`、`wcstold`は10進数と16進数を読み取り、`INF`、`INFINITY`、`NAN`はCロケールで読み取る。変換中、`endptr`は最初の未読要素のアドレスを受け取る。DCPU-32 ABIにより、`float`はbinary32を、`double`と`long double`はbinary64を使用する。解析は最近接偶数への丸めを使用する。ラベル`NAN(...)`は認識され、固定のペイロードを持つquiet NaNを生じる。[POSIX strtod](https://pubs.opengroup.org/onlinepubs/9799919799/functions/strtod.html) · [実装](src/float_parse.rs)

[ゲストチェック](tests/crt-main.s)は`main`のみを定義し、両方のアーカイブにリンクする。`make -C os check`はロードモードと、通常サービスと9Pサービスによる`execvp`の繰り返し、環境の継承、ABIレジスタ、完了登録の32、および`waitpid`内のステータスをチェックする。

<a id="строки-и-буферы-c"></a>

<a id="c-strings-and-buffers"></a>

### Cの文字列とバッファ

`<string.h>`は文字列とバイナリバッファのコピー、比較、検索を提供する。`strnlen`、`strncmp`、`strncpy`は指定されたバイト数以内で読み取る。`stpncpy`は最初に追加されたゼロまたは埋められた範囲の終端へのポインタを返す。`strlcpy`と`strlcat`は切り捨てなしで必要とされた長さを返す。切り捨てチェックの例は`strlcpy(dst, src, sizeof dst) >= sizeof dst`のようになる。`strdup`と`strndup`は`free`を介して解放しなければならないメモリを割り当てる。

`strtok_r` は状態を呼び出し元が提供するポインタに保存し、複数の文字列をインターリーブして解析できます。`strcoll`、`strxfrm`、および `<strings.h>` の大文字小文字を区別しない比較は C ロケールで動作します。`strerror_r` はエラーコードを直接返し、`<stdio.h>` の `perror` は現在の `errno` の診断情報を `stderr` に書き込みます。

通常の`memcpy`、`memmove`、`memset`、`memcmp`はDCPU-32環境のマシン関数を使用する。`make -C os check`は独立したアセンブラアプリケーションからABIをチェックし、アクセス不能なページの隣で境界付き読み取りをチェックする。[ヘッダ](include/string.h) · [実装](src/ffi/strings.rs) · [ゲストテスト](src/bin/strings-probe.rs)

<a id="сортировка-и-поиск-в-массивах-c"></a>

<a id="sorting-and-searching-in-c-arrays"></a>

### C配列のソートと検索

`qsort(items, count, sizeof *items, compare)`は配列を`O(count log count)`回の比較で定数の補助メモリを用いてその場でソートする。比較関数は配列要素へのポインタを受け取る。`qsort_r(items, count, sizeof *items, compare, context)`では、ポインタ`context`が比較関数の第3引数になる。等しい要素の順序は不定である。`bsearch(&key, items, count, sizeof *items, compare_key)`はキーを第1引数として比較関数に渡し、一致する1つの要素へのポインタまたは`NULL`を返す。空の配列では、これらの関数は比較関数の呼び出しをスキップする。[ヘッダ](include/stdlib.h) · [実装](src/ffi/array.rs) · [ゲストチェック](tests/array.s)

`<search.h>`では、`lfind(&key, items, &count, sizeof *items, compare)`と`lsearch()`が同じ引数で利用可能である。それらは要素を順にチェックし、最初の一致へのポインタを返す。一致がない場合、`lfind()`は`NULL`を返し、`lsearch()`はキーを次の配列要素にコピーしてカウントをインクリメントする。呼び出し元が挿入用の領域を割り当てる。`insque()`と`remque()`は線形リストと循環リストを扱う。各要素の最初の2つのフィールドは、次の要素と前の要素へのポインタを含む。[ヘッダ](include/search.h) · [検索](src/ffi/array.rs) · [キュー](src/ffi/queue.rs) · [ゲストチェック](tests/array.s)

`<search.h>`のハッシュテーブルは`hcreate(count)`を呼び出すことで作成される。`hsearch((ENTRY){key, data}, FIND)`は文字列の内容で検索し、`ENTER`は一致がない場合にレコードを挿入する。`ENTER`を繰り返しても以前のキーとデータは残る。レコードへのポインタは`hdestroy()`まで有効である。テーブルはポインタを格納するため、キー文字列はその間ずっとアクセス可能で不変でなければならない。`hdestroy()`はテーブルのメモリを解放する。キーとデータのメモリは呼び出し元が解放する。テーブルが満杯の場合、新しい`ENTER`は`NULL`を返し、`ENOMEM`を設定する。[実装](src/ffi/hash_search.rs) · [ゲストチェック](tests/array.s)

探索木では、`posix_tnode *root = NULL`を宣言し、`&root`を`tsearch()`、`tfind()`、`tdelete()`に渡す。`tsearch()`はキーへのポインタを格納し、等しいキーを再挿入すると既存のノードを返す。`tdelete()`はノードのメモリを解放し、必要に応じてルートを更新する。ルートを削除する場合、結果が非ゼロかどうかをチェックできる。キーのメモリはアプリケーションに属する。`twalk(root, visit)`はレベル0から始めて深さ優先走査順にハンドラを呼び出す。走査は定数の補助メモリを使用する。平衡でない木は、ソートされたキーを挿入すると連鎖に退化し得る。[実装](src/ffi/tree_search.rs) · [ゲストチェック](tests/tree-search.s)

<a id="разбор-аргументов-c-программы"></a>

<a id="parsing-c-program-arguments"></a>

### Cプログラムの引数の解析

`<unistd.h>` で宣言された `getopt(argc, argv, "ab:")` は各短オプションの文字を返します。例えば、`-abvalue` は最初に `a` を、次に `optarg` 内の値 `value` を持つ `b` を返します。戻り時 `-1` では、インデックス `optind` は最初のオペランドまたはリストの末尾を指します。区切り文字 `--` はスキップされます。不明なオプションの場合、`?` が返され、`optopt` にその文字が含まれます。先頭のコロンは診断を無効にし、必須引数の欠落時の結果を `:` に変更します。`opterr = 0` は診断のみを無効にします。[ヘッダー](include/unistd.h) · [シェル getopts による一般的な解析](src/options.rs) · [POSIX getopt](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getopt.html)

`<stdlib.h>` の `getsubopt` は可変の引数文字列を解析します。例えば `ro,size=64k` です。カンマをゼロバイトに置き換え、ポインタを次のフィールドへ進めます。結果は終端 NULL を含む配列内のキーのインデックス、または不明なキーの場合は `-1` です。値は最初の `=` 文字の後に始まります。`size=` の場合は空文字列、`ro` の場合は NULL です。実装は不明なキーについてもこの規則を維持します。[C ABI 実装](src/ffi/options.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getsubopt.html)

`dcpu32_user::regex::parse`はBREまたはEREのバイトパターンをトークンに解析し、キャプチャグループの数を返す。解析はBREの後方参照、Cロケールのブラケット式、EREの最短繰り返し修飾子を考慮する。関数は解析しながらトークンをレシーバに渡す。トークン用のメモリ割り当てはレシーバに残る。[エントリポイント](src/regex.rs) · [ゲストチェック](src/bin/strings-probe.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap09.html)

`Regex::compile(pattern, syntax)?.matcher()?.is_match(line, options)`は一致が存在するかどうかをチェックする。`Matcher`オブジェクトは各文字列に対して再利用できる。オートマトンは各状態を入力位置ごとに最大1回処理する。文字列の先頭と終端のチェック、Cロケールでの大文字小文字を区別しないマッチング、および`REG_NEWLINE`の規則がサポートされる。区間は65 536個のオートマトン命令に展開される。超過した場合は`CompileError::Space`が返される。BREの後方参照では、エンジンは各分岐に対して別々のキャプチャを格納し、参照をそのグループの最後の一致と比較する。65 536個の異なる分岐状態を超えた場合、検索は`ENOMEM`を返す。`Matcher::find_longest(input, options)`は一致全体のバイト範囲を返す。それは最も早い開始を選び、単一の開始に対しては最長の範囲を選ぶ。キャプチャに対して、`CaptureRegex::compile`はすべてのグループの命令を格納する。`CaptureMatcher::find_unique_captures`は、選択された一致への経路が要求されたグループに対して同じ結果を与える場合にグループ範囲を返す。空のグループは等しい境界を持ち、スキップされたグループは`None`で表される。境界が異なる場合、`CaptureError::Ambiguous`が返される。`CaptureMatcher::find_captures_longest`は貪欲な選択順序を適用する。それは部分式の長さを左から右へ比較し、最後のグループを返す前に繰り返し反復の長さを考慮する。例えば、`abcd`に対してパターン`.*(.*)`はグループ`4..4`に対して返す。`CaptureMatcher::find_captures`は最短の繰り返しを考慮する。`abc abc`に対してパターン`.*?c`は`0..3`を返し、`.*c`は`0..7`を返す。[オートマトン](src/regex/matcher.rs)

C では `<regex.h>` をインクルードし、`regcomp()` でパターンをコンパイルし、`regexec()` を呼び出し、`regfree()` でオブジェクトを解放します。`regmatch_t` にはバイト境界が含まれます。最初の要素はマッチ全体を表し、スキップされたグループには `-1, -1` が入ります。`REG_NOSUB` では検索結果で十分なため、マッチ配列は NULL に置き換えられます。`REG_MINIMAL` は ERE の繰り返しをデフォルトで最短にし、特定の繰り返しに末尾の `?` を付けると最長に戻ります。`regerror()` は NUL を含む診断文字列の必要なサイズを、切り詰めの場合も含めて報告します。実装は選択されたロケールを使用し、エンジンのリソースが枯渇した場合は `REG_ESPACE` を返します。[ヘッダ](include/regex.h) · [C ABI 実装](src/ffi/regex.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/regcomp.html)

<a id="обход-каталогов"></a>

<a id="directory-traversal"></a>

### ディレクトリ走査

`nftw()` は `<ftw.h>` からツリー内の各オブジェクトに対してアプリケーション関数を呼び出し、その最初の非ゼロのコードを返す。例えば、`nftw("/tmp", visit, 1, FTW_PHYS | FTW_DEPTH)` は要素をそのディレクトリより前に訪問し、参照を `FTW_SL` として渡す。論理的な走査はシンボリックリンクをたどり、祖先を組 `st_dev` と `st_ino` によって検査する。`FTW_MOUNT` はリストを元のデバイスに制限し、`FTW_XDEV` は境界にあるディレクトリも報告する。`FTW_CHDIR` はオブジェクトの親ディレクトリからアプリケーション呼び出しを実行し、戻る前に保存されたパスから作業ディレクトリを復元する。正のディスクリプタ上限を渡すこと。走査は降下する前に親の位置を保存し、再オープン時にディレクトリ識別子を検査する。`PATH_MAX` より短いパスには、1 つのディスクリプタで十分である。より長いパスを走査するには、少なくとも 2 の上限を渡し、`FTW_CHDIR` を無効のままにすること。[Rust API](src/walk.rs) · [C ヘッダ](include/ftw.h) · [POSIX nftw](https://pubs.opengroup.org/onlinepubs/9799919799/functions/nftw.html)

`ftw()` は POSIX.1-2017 インターフェースを持つアプリケーション向けに 3 引数のコールバックを提供します。ディレクトリをその内容より先に訪問し、解決可能なシンボリックリンクをたどり、壊れたリンクを `FTW_SL` として報告します。走査は 9P 上で同じ POSIX ファイル操作を実行し、最初の非ゼロのコールバック結果を返します。[C ABI 実装](src/ffi/walk.rs) · [POSIX.1-2017 ftw](https://man7.org/linux/man-pages/man3/ftw.3p.html)

<a id="сопоставление-шаблонов"></a>

<a id="pattern-matching"></a>

### パターンマッチング

`fnmatch()` は `<fnmatch.h>` から、C ロケールで文字列をシェルパターンと照合する。例えば、`fnmatch("src/*.RS", "src/lib.rs", FNM_PATHNAME | FNM_CASEFOLD)` は `0` を返す。不一致の場合、`FNM_NOMATCH` が返される。`FNM_PATHNAME` は明示的な `/` を要求し、`FNM_PERIOD` は先頭のドットの照合を制限し、`FNM_NOESCAPE` はバックスラッシュを通常の文字にする。`FNM_IGNORECASE` は `FNM_CASEFOLD` と等価である。Rust API はバイトスライスを受け取り、`bool` を返す。[ヘッダ](include/fnmatch.h) · [共有 Rust モジュール](src/pattern.rs) · [POSIX fnmatch](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fnmatch.html)

`glob()` は `<glob.h>` から名前パターンを展開する。例えば、`glob("/catalog/item-0[0-2]", 0, NULL, &paths)` は `paths.gl_pathv` 内のソートされたリストを返す。リストは null ポインタで終わる。`GLOB_APPEND` は以前のグループの順序を保ちながら新しいグループを追加し、`GLOB_DOOFFS` は最初のグループの前に null ポインタを予約する。使用後は `globfree(&paths)` を呼び出すこと。

展開は C ロケールでのマッチングとソートを使用します。リテラルなコンポーネントは通常のルックアップを受け、置換を含むコンポーネントは POSIX サービスとその 9P クライアントを通じてディレクトリを読み取ります。読み取りまたはオープンのエラーは `errfunc` が受け取ります。それが非ゼロの値を返すか `GLOB_ERR` が設定されている場合、関数は `GLOB_ABORTED` を返し、すでに見つかったパスを保持します。走査中、同時に開かれるディレクトリは最大 1 つです。ルックアップには `PATH_MAX` のゲスト上限が適用されます。[ヘッダ](include/glob.h) · [パス展開](src/glob.rs) · [POSIX glob](https://pubs.opengroup.org/onlinepubs/9799919799/functions/glob.html)

<a id="временные-файлы-и-каталоги"></a>

<a id="temporary-files-and-directories"></a>

### 一時ファイルとディレクトリ

`mkstemp` と `mkdtemp` は変更可能なテンプレートの最後の 6 つの `X` を置き換えます (例: `/tmp/report-XXXXXX`)。`mkstemp` は `umask` を考慮してパーミッション `0600` で新しいファイルを作成し、読み書き用のディスクリプターを返します。`mkdtemp` は `umask` を考慮してパーミッション `0700` でディレクトリを作成し、C ではテンプレートへのポインターを返します。`dcpu32_user::temporary` の Rust バージョンは NUL なしのスライスを受け入れ、`Result` を返します。名前は PID、単調クロック、およびカウンターを考慮して選択されます。衝突はサーバー上のアトミックな作成によって処理され、クライアントは最大 128 個の名前を試します。エラーが発生した場合、テンプレートはそのまま残ります。使用後はディスクリプターを閉じ、一時オブジェクトを削除してください。[C ヘッダー](include/stdlib.h) · [Rust API](src/temporary.rs) · [OpenBSD ドキュメント](https://man.openbsd.org/OpenBSD-8.0/mkstemp.3)

`mkostemp` は `mkstemp` と同じ規則でファイルを作成し、フラグ `O_APPEND`、`O_CLOEXEC`、`O_CLOFORK`、`O_DSYNC`、`O_RSYNC`、`O_SYNC` を受け付けます。フラグは元の作成リクエストに渡されます。無効なフラグは `EINVAL` を生じ、テンプレートはそのまま残ります。[Rust API](src/temporary.rs) · [C ヘッダ](include/stdlib.h) · [mkostemp の説明](https://man.openbsd.org/mkdtemp.3)

<a id="буферизованные-потоки-c"></a>

<a id="buffered-c-streams"></a>

### バッファ付き C ストリーム

`remove(path)` は通常のエントリまたは空のディレクトリを削除します。POSIX サービスはエントリの種類を確認し、単一のリクエストで削除を行います。シンボリックリンクは完全に削除され、そのターゲットは保持されます。開いているファイルはそのディスクリプタを通じて引き続きアクセス可能です。9P プロファイルでは、削除は既存の `Tunlinkat` に渡されます。[Rust API](src/client.rs) · [C ABI](include/stdio.h) · [POSIX remove](https://man7.org/linux/man-pages/man3/remove.3p.html)

[stdio.h](include/stdio.h) の `tmpnam()` は、`/tmp` でのチェック時に空いていた名前を返します。呼び出し元はサイズ `L_tmpnam` のバッファを渡すか、ライブラリメモリへのポインターを取得できます。一時ファイルをアトミックに作成するには、`mkstemp` または `tmpfile` を使用します。[POSIX tmpnam](https://pubs.opengroup.org/onlinepubs/9799919799/functions/tmpnam.html)

`tmpfile()` は、`0600` より広くない権限でモード `wb+` の一時的な通常ファイルを開きます。POSIX サービスは `/tmp` の権限を確認し、tmpfs は名前なしでリンクカウント 0 の inode を即座に割り当てます。ファイルは、`dup` を介して作成されたものを含め、開かれたディスクリプタを通じて引き続きアクセス可能です。9P プロファイルでは、サービスはローカル IPC 経由で `Ttmpfile` (220) を渡します。ルート `tmp` のリクエスト `fid` では、モード、UID、GID が 4 つの 32 ビットリトルエンディアンフィールドとして渡されます。再利用された `fid` が新しい inode を指し始め、`Rtmpfile` (221) がその QID を返します。クライアントは名前を生成せずに単一の IPC 呼び出しで作成を要求します。ワーカー pthread は `pthread_join` を介して開かれたストリームを別のスレッドに渡すことができます。[9P request](src/ninep/server.rs) · [Guest check](src/bin/stdio-probe.rs) · [POSIX tmpfile](https://man7.org/linux/man-pages/man3/tmpfile.3p.html)

`memfd_create(name, flags)` は `<sys/mman.h>` から匿名の tmpfs inode を作成し、読み書き用のファイルディスクリプタを返す。最大 249 バイトの名前がラベルとして機能する。現在の tmpfs では、1 つのファイルが 64 KiB を保持する。`MFD_ALLOW_SEALING` は `fcntl(F_ADD_SEALS)` を介して制限を追加できる。`MFD_CLOEXEC` は exec 時にクローズするようディスクリプタをマークする。ローカル 9P リクエスト `Tfileseals` (236) は `fid[4], op[4], arg[4]` を渡し、`Rfileseals` (237) でシールマスクを返す。シールは書き込み時と inode サイズ変更時に検査される。`F_SEAL_WRITE` が追加されると、POSIX サービスはマイクロカーネル内で書き込みが許可されているすべての共有マッピングを検査する。[ゲスト検査](src/bin/linux-file-probe.rs)


関数 `fmemopen(buffer, capacity, mode)` はプロセスメモリ内の固定容量バッファ上でストリーム `FILE` を開きます。読み取りは埋め込まれたゼロバイトを保持します。モード `a` は最初のゼロバイトから開始し、各書き込みはデータを末尾に追加します。モード `w` は空のストリームで開始します。データが増えると、そのためのスペースが残っていれば終端のゼロが書き込まれます。容量を超える書き込みは、バッファされたデータが渡されたときに `ENOSPC` を生じます。NULL ポインタの場合、`+` を伴うモードはストリームのクローズ時に解放されるメモリを割り当てます。`b` を伴うモードは、それを伴わない対応するモードと同じ方法でバイトを処理します。`fileno` は `EBADF` を返します。[ヘッダ](include/stdio.h) · [メモリアダプタ](src/ffi/stdio/memory.rs) · [POSIX fmemopen](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fmemopen.html)

`open_memstream(&buffer, &length)` はプロセスメモリ内に書き込み用の成長するバイトストリームを開きます。`fflush` または `fclose` が成功した後、ライブラリはポインタと、現在位置とデータ長の最小値を公開します。`SEEK_END` はデータ全長からのオフセットを測定します。巻き戻しは末尾を保持し、終端を超える書き込みはギャップをゼロで埋めます。クローズが成功した後、`free` を介してバッファを解放してください。ゲストテストは結果のバイトを通常ファイルに保存し、両方のファイルプロファイルで読み戻します。[実装](src/ffi/stdio/memstream.rs) · [ゲストチェック](src/bin/stdio-probe.rs) · [Austin Group の明確化](https://www.austingroupbugs.net/view.php?id=1858)

`popen(command, "r")` はコマンドの標準出力を読み取り、`popen(command, "w")` はその標準入力に書き込みます。コマンドは、現在の C 環境を持つゲスト `/bin/sh -c --` を介して実行されます。モード `re` と `we` は、作成時にパイプの両端で `FD_CLOEXEC` をアトミックに設定します。起動により、新しいシェル内の以前のストリーム `popen` のディスクリプタが閉じられます。`pclose` はストリームを閉じ、正確にそのプロセスを待機し、ステータスを `waitpid` 形式で返します。ステータスがすでに回収されている場合、呼び出しは `ECHILD` を伴う `-1` を返します。[Implementation](src/ffi/stdio/process.rs) · [POSIX pclose](https://man7.org/linux/man-pages/man3/pclose.3p.html)

`pclose` 中の遅延キャンセルでは、ライブラリは `SIGKILL` で子シェルを終了させ、シグナルが正常に配信された場合はそのステータスを回収します。`FILE` テーブルのスロットとロックは、スレッドクリーンアップハンドラが呼び出される前に解放されます。同じ順序は、ゲスト libc が `fclose` または `freopen` を介してストリーム `popen` を閉じる場合にも適用されます。[Guest check](tests/pthread-cancel-pclose.c)

`<stdio.h>` は `stdin`、`stdout`、`stderr`、および `fopen`、`fdopen`、`freopen` を介したオープンを提供します。通常モードは最大 1024 バイトのバッファを使用し、端末 `stdin` と `stdout` は行バッファモードを使用し、`stderr` は即座に書き込みます。`setvbuf` はストリームを扱う前にモードを選択するかカスタムバッファを渡すことを可能にします。`fdopen(fd, "a")` では、`O_APPEND` フラグが共有オープン記述に適用されます。`freopen` はファイルパスを受け付けます。

POSIX.1-2024 のモード修飾子 `e` は `FD_CLOEXEC` を設定します。`fopen` と `freopen` はファイルを開くときにこのフラグをアトミックに設定します。`fdopen` は既存の記述子にこのフラグを設定し、他の記述子フラグを保持します。`x` は `w` と `a` モードで排他的なファイル作成を要求します。`r` モードと `fdopen` では `x` に効果はありません。

ストリームを開くとき、libc は POSIX サービスにアクセスするかメモリを割り当てる前に、`FILE` テーブルのスロットをアトミックに予約します。オープンの失敗はスロットをテーブルに返します。2 つの pthread が同時に `tmpfile()` を呼び出し、独立したストリームを取得できます。

バイト単位、文字列、ブロック操作が利用可能で、`ungetc` を介した単一の戻りバイト、EOF とエラーのインジケータ、`fflush` と 64 ビットの `fseeko` と `ftello` があります。ストリーム位置は未読およびプッシュバックされたバイトを考慮します。

`flockfile()` と成功した `ftrylockfile()` はネストを考慮してストリーム `FILE` をロックします。各ロックは `funlockfile()` への呼び出しで解放されます。各 `FILE` に対して、libc は再帰的な pthread ミューテックスを使用します。ストリームがビジーの場合、`ftrylockfile()` は即座に非ゼロの値を返し、通常の書き込みは所有者を待ちます。`fork()` 後の子プロセスでは、ストリームロックはリセットされます。明示的な `fflush(NULL)` はストリームを 1 つずつロックします。端末読み取り前の自動フラッシュ中、libc はビジーのストリームをスキップし、2 つのリーダーが互いを待たないようにします。`getc_unlocked()`、`getchar_unlocked()`、`putc_unlocked()`、`putchar_unlocked()` は通常のストリームバッファと同じ EOF およびエラーの規則を使用します。[ヘッダ](include/stdio.h) · [POSIX flockfile](https://pubs.opengroup.org/onlinepubs/9799919799/functions/flockfile.html)

`fopen("/tmp/log", "w")` から始め、`fputs` を介して文字列を書き込み、結果 `fclose` を確認します。エンドツーエンドテストは両方のファイルプロファイルでコマンド `make -C os check` を用いて実行されます。[ヘッダ](include/stdio.h) · [ストリーム状態](src/stdio.rs) · [C ABI アダプタ](src/ffi/stdio.rs) · [ゲストテスト](src/bin/stdio-probe.rs)

<a id="форматированный-вывод-c"></a>

<a id="formatted-c-output"></a>

### 書式付き C 出力

`printf`、`fprintf`、`dprintf`、`sprintf`、`snprintf` および `va_list` を伴うそれらの変種は共通のフォーマッタを使用します。例えば `snprintf(buf, sizeof buf, "%s: %.2f", "size", 2.5)` は `size: 2.50` を生成し、バッファがより短くても 10 を返します。サポートされるのは整数、`%f`、`%e`、`%g`、`%a` 形式のバイナリ浮動小数点数、ポインタ、文字列、`%n`、引数からの幅と精度です。`n$` の番号付けは最大 64 個の引数を可能にします。C ロケールの規則は `%lc`、`%ls` およびそれらの XSI 同義語にも適用されます。`long double` は DCPU-32 ABI に従って binary64 として渡されます。[フォーマッタ](src/printf.rs) · [C ABI アダプタ](src/ffi/stdio/print.rs) · [POSIX fprintf](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fprintf.html)

`scanf`、`fscanf`、`sscanf` および `va_list` を伴う変種は、整数と浮動小数点数、テキスト、文字セット、ポインタを解析します。位置引数、幅制限、代入抑制、`%n`、および `%c`、`%s`、`%[` に対する `%m` を介したバッファ割り当てが利用可能です。`%m` バッファは呼び出し元によって `free` を介して解放されます。不完全な指数部では、数値プレフィックスが消費され、最初の非一致バイトがストリームに残ります。例えば、`100er` と `%f` では代入はなく、次の `fgetc` は `r` を読み取ります。[Implementation](src/scanf.rs) · [POSIX fscanf](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fscanf.html)

`wscanf`、`fwscanf`、`swscanf` および `va_list` を伴う変種は同じ解析を使用し、フィールド幅と `%n` をワイド文字で測定します。`%[` セットは完全な `wchar_t` 値を比較します。`%lc`、`%ls`、`%l[` では結果はワイドのままで、`l` がない場合は C ロケールのバイトに変換され、`EILSEQ` を生じる可能性があります。[POSIX fwscanf](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fwscanf.html)

<a id="виртуальная-память"></a>

<a id="virtual-memory"></a>

### 仮想メモリ

ワーカー pthread はファイルマッピング `MAP_PRIVATE` または `MAP_SHARED` を作成し、`msync` を呼び出してそのプロセスの別のスレッドをマップできます。共有書き込み可能マッピングには読み書き用に開かれたディスクリプタが必要です。[exFAT ゲストチェック](src/bin/exfat-probe.rs)

C では `<sys/mman.h>` をインクルードし、`mmap(0, 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0)` を呼び出します。成功時はページがゼロで埋められ、エラー時は `MAP_FAILED` が返され、`errno` が設定されます。Rust では同じ呼び出しが `dcpu32_user::vm` で利用可能で、`Result` を返します。`munmap` はページを解放し、`mprotect` はパーミッションを変更します。実行可能コードの場合は、まずバイトを書き込み、次に書き込みパーミッションを削除して実行を許可します。

匿名マッピングは `MAP_PRIVATE` と `MAP_SHARED` をサポートします。`fork` 後、プライベートページはコピーされ、共有マッピングでは親と子が互いの書き込みを見ます。各プロセスは `mprotect` を介して自身のマッピングのパーミッションを変更します。`MAP_FIXED` は範囲全体と利用可能なメモリを検証した後、呼び出しプロセスのマッピングを置き換えます。共有ページはそれへの最後の参照が削除された後に解放されます。操作は長さを 4096 バイトに切り上げます。

ファイル `MAP_PRIVATE` は読み取り用に開かれた通常ファイルのディスクリプタと、ページサイズの倍数であるオフセットを受け付けます。クライアントは位置指定 POSIX 呼び出しを介してデータを読み取り、9P プロファイルではこれがファイルサーバーに接触します。ディスクリプタのオフセットは保持されます。マイクロカーネルは準備されたページを指定されたパーミッションで公開し、`MAP_FIXED` では成功した読み取り後に以前の範囲を置き換えます。最後の部分ページはゼロで埋められます。EOF を超えた完全なページへの許可された操作タイプでのアクセスは `SIGBUS` を生じます。

POSIX サービスは読み込みからマッピングの公開まで、準備全体で開かれたファイル記述を保持します。参照を保持した後は、並行する `close` や `dup2` でソースが変わることはありません。準備が完了するまで、一時的な I/O 参照を一つ使用します。

プライベートファイルマッピングの準備中に行う内部の位置指定読み取りでは、遅延キャンセル要求が保留されます。公開 API の `pread` と `preadv` は引き続きキャンセルポイントです。[ゲスト側チェック](tests/pthread-cancel-positioned.c)

マッピングは、ディスクリプタが閉じられた後もアクセス可能なデータのコピーを保持します。プライベートコピーへの後続の書き込みはプロセス内に残ります。POSIX サービスは、EOF を超えるページや `fork` 後のマッピングを含め、最後のページが削除されるまで、開かれた記述とそれに関連する `fid` を保持します。マイクロカーネルは不透明な番号で解放を報告します。単一の POSIX サービスは一度に最大 64 のファイルマッピングを持ち、それぞれがディスクリプタのクローズ後も存続できます。コピーの準備には、範囲を置き換える場合でも一時的なアドレス空間とメモリが必要です。`make -C os check` は、CPU キャッシュの有無にかかわらず、通常プロファイルと 9P プロファイルでマッピングチェックを実行します。[Rust client](src/vm.rs) · [Reference in the POSIX service](src/server/file_mapping.rs) · [Guest test](src/bin/vm-probe.rs) · [POSIX mmap](https://pubs.opengroup.org/onlinepubs/9799919799/functions/mmap.html)

ファイル `MAP_SHARED` は、ブート ustar の不変ファイルをサポートします。9P プロファイルでは、POSIX サービスは開かれた `fid` で `Tstatfs` を介してボリュームタイプを確認し、`Tread` を介してデータを読み取ります。ページがマッピングされている間、このファイルの独立した `mmap` は、異なる開かれたディスクリプタを介する場合も含め、そのオフセットによって同じ物理フレームを使用します。カーネルは最後のマッピング後にフレームを解放します。すでにマッピングされたページで完全にカバーされるリクエストは、ファイル内容を読み取らずに処理されます。部分ヒットでは、サービスは要求されたデータ範囲全体を一時的に準備します。

exFAT ファイルサーバは、永続ボリューム上の読み取り可能かつ書き込み可能な `MAP_SHARED` をサポートします。最初のマッピングは、ファイルサイズをページ単位に切り上げたサイズの連続した共有 RAM 範囲をサービス内に予約します。同じ inode の独立したマッピングは同じページを使用します。`pwrite` を介した書き込みは、クライアントに応答する前に RAM 内の影響を受けるバイトを更新します。`MAP_SHARED` を介した変更は `pread` を介して即座に可視になります。書き込み権限は、マッピング作成時に `O_RDWR` を必要とします。それはそのディスクリプタが閉じられた後も保持されます。ファイルがすでに割り当てられた範囲を超えて成長した場合、新しい `mmap` は、以前のマッピングが削除されるまで `ENOMEM` を返します。

ファイルサーバは、書き込みが発生するたびに共有 RAM からセクタバッファにデータをコピーします。マイクロカーネルは、ユーザーエイリアスを介した書き込み、またはカーネルがアプリケーションバッファにコピーすることによって影響を受けるページのファイルオフセットを収集します。単一の要求は、現在の EOF によって制限された、最初に変更されたページから最後に変更されたページまでの範囲を保存します。それらの間の未変更のページが書き込みに含まれる場合があります。`msync(MS_SYNC)`、`fsync`、`fdatasync` は、同じ inode の別のディスクリプタを介して同期が要求された場合でも、媒体へのフラッシュを待ちます。`MS_ASYNC` は書き込みをキューに入れます。バックグラウンド処理と最後のマッピングの削除も変更を保存します。エラーの後、不完全な書き込みは、再試行されるまでページと範囲を保持します。`make -C os exfat-check` は、マッピングがまだ生きている間に、再起動後の一貫性と読み取りをチェックします。

ustar の `PROT_WRITE` は、マッピングの作成時および後続の `mprotect` 時に、EOF を超えたページを含めて禁止されています。[POSIX マッピング権限](https://pubs.opengroup.org/onlinepubs/9799919799/functions/mprotect.html)

通常ファイル `/tmp` は、書き込み可能な `MAP_SHARED` をサポートします。`read`、`write`、および独立したマッピングは同じ RAM ページで動作します。`O_RDWR` で開くと、後で `mprotect` を介して書き込みアクセスを追加できます。`O_RDONLY` はデータへの読み取り専用アクセスを提供します。権限は `close` と `fork` の後も保持され、ライブマッピングは `unlink` の後もファイルを保持します。

ローカル 9P リクエスト `Tgetpages` (210) は、`u32` 形式で読み取り用に開かれた 1 つの `fid` を受け入れます。レスポンス `Rgetpages` (211) には、ファイルサービス内の仮想アドレスとファイルサイズが含まれ、どちらも `u32` リトルエンディアン形式です。拡張は信頼されたブート IPC チャネルで有効になります。カーネルは `BORROW_SHARED_CALLER` を介してページを呼び出しプロセスに関連付け、最後の部分ページの末尾をアトミックにゼロ化します。元の EOF を超えたページ全体へのアクセスは `SIGBUS` を引き起こします。サイズ変更後、古いマッピングの追加または削除された部分へのアクセスは POSIX では未定義です。EOF を超える書き込みはファイルを拡張しません。[Operation ABI](../abi/src/vm.rs) · [POSIX mmap semantics](https://man7.org/linux/man-pages/man3/mmap.3p.html)

exFATでは、同じ`fid`上で`Tgetpages`が繰り返されても、その領域への参照は1つだけ保持されます。追加の`u32`は、同じinodeに対して`O_RDWR`で開かれた`fid`を渡すことで、元の`fid`を通じた保存を可能にします。`Twritepages`（214）は、元の`fid`と整列された範囲境界を3つのリトルエンディアン`u32`として渡します。上限は含まれません。単一の`fid`を持つメッセージ変種は、保持されている領域全体を保存します。空の応答`Rwritepages`（215）はデータの保存後に到着します。最後のマッピングが削除された後、POSIXサービスは同じ`fid`を伴う`Tputpages`（212）を送信します。空の応答`Rputpages`（213）は、ディスクリプタの寿命に関係なく参照の解放を確認します。`Tclunk`もページへの残りの参照を解放します。

`MAP_SHARED` の tmpfs ページをページアウトすると、通常の読み取りと同様に、同じ inode の `atime` がマークされます。マークはマッピングの準備時に一度設定されます。ページがページアウトされた後にマッピングの作成が失敗した場合、設定されたマークが残る可能性があります。

`msync` は Rust と C で利用できます。アドレスはページ整列されている必要があり、範囲はページ全体に丸められます。マッピング内のホールは、ファイルサービスにアクセスする前に `ENOMEM` を生成します。`MS_SYNC` と `MS_ASYNC` のいずれかを指定し、オプションで `MS_INVALIDATE` を追加します。`MS_SYNC` は、影響を受ける各 tmpfs ファイルを一度同期します。9P プロファイルでは、`Tfsync` への応答を待ちます。tmpfs ではデータはすでに共有 RAM にあり、`MS_INVALIDATE` は追加のアクションを必要としません。プライベートページ、匿名メモリ、および不変ファイルは範囲チェックを通過します。[POSIX msync セマンティクス](https://man7.org/linux/man-pages/man3/msync.3p.html)

共有エイリアスを介した最初の許可された書き込み試行、またはカーネルからそのようなマッピングへのコピーが成功すると、tmpfs ファイルがマークされます。このファイルの任意のエイリアスを介した `msync` は、`mtime` と `ctime` を更新します。POSIX サービスは、最後のマッピングが削除された後 (プロセス終了時を含む)、または書き込み通知からモノトニッククロックで 100 ミリ秒が経過した後にもマークを更新します。タイマーはイベントで開始されます。同じ間隔内の繰り返しの書き込みは合体されます。

9P プロファイルの tmpfs の場合、マークを更新すると `Tsetattr` がトリガーされます。exFAT では、マークはマッピングデータが保存されるときに書き込まれます。一時的なエラーの後、サービスはファイル参照が保持されている間、要求を再試行します。DCPU-32 は `CAS` を比較する前に権限をチェックするため、比較が一致しない試行でもファイルをマークする可能性があります。[POSIX mmap セマンティクス](https://man7.org/linux/man-pages/man3/mmap.3p.html)

直接公開呼び出しを持つ古い ELF は、以前のコピー動作を保持します。ファイル参照を保持するには、現在のライブラリでアプリケーションを再ビルドしてください。

`posix_madvise(address, length, advice)` は `POSIX_MADV_NORMAL`、`RANDOM`、`SEQUENTIAL`、`WILLNEED`、および `DONTNEED` を受け入れます。マイクロカーネルは、`PROT_NONE` を持つページや EOF を超えたファイルページを含め、指定された範囲のすべてのページをチェックします。アドレスはページ整列されている必要があります。長さがゼロの場合、整列とセレクタがチェックされます。範囲がギャップに落ちるかアドレス空間をオーバーフローする場合、`ENOMEM` が返されます。現在、ページは事前に割り当てられるため、ヒントはページ、アクセス権、およびファイルデータを変更しません。C 関数はエラー番号を直接返し、`errno` を保持します。[Rust API](src/vm.rs) · [C ABI](include/sys/mman.h) · [ゲストチェック](src/bin/vm-probe.rs) · [POSIX posix_madvise](https://man7.org/linux/man-pages/man3/posix_madvise.3p.html)

`mlock()` と `munlock()` は、バイト範囲と交差するすべてのページに適用されます。`mlockall(MCL_CURRENT)` は現在のマッピングをロックし、`MCL_FUTURE` は新しいマッピングのロックを有効にします。`munlockall()` は両方の設定を削除します。呼び出しは [<sys/mman.h>](include/sys/mman.h) と Rust モジュール `dcpu32_user::vm` から利用できます。`sysconf()` は両方のバリアントのサポートを報告します。

ゲストの利用可能なページはすでに RAM にあります。マイクロカーネルは各仮想マッピングのロックを保存します。同じ物理ページの 2 つのマッピングは独立したロック状態を持ちます。`fork()` と `exec()` はクリーンなロック状態で開始します。`msync(MS_INVALIDATE)` はロックされたページと交差する場合に `EBUSY` を返します。ホールのある範囲の場合、`mlock()` と `munlock()` は `ENOMEM` を返し、ファイルの終わりを超えたページをロックしようとすると、`mlock()` は `EAGAIN` を返します。[マイクロカーネルアカウンティング](../kernel/src/dcpu32/memory/anonymous/locks.rs) · [ゲストチェック](tests/memory-lock.c)

<a id="именованная-общая-память-posix"></a>

<a id="posix-named-shared-memory"></a>

### POSIX 名前付き共有メモリ

Cでは、`<fcntl.h>`と`<sys/mman.h>`をインクルードします。Rustでは、`dcpu32_user::{shm_open, shm_unlink, ftruncate}`と`dcpu32_user::vm`の関数を使用します。最初のプロセスは`shm_open("/example", O_CREAT | O_EXCL | O_RDWR, 0600)`を作成し、`ftruncate(fd, 4096)`を介してサイズを設定します。2番目のプロセスは`shm_open`を介して同じ名前を開きます。両方のプロセスが`MAP_SHARED`を伴って`mmap`を呼び出し、互いの書き込みを確認します。

名前は `/` で始まり、最大 255 バイト長の単一コンポーネントを含みます。POSIX サービスは、所有者、モード、および `umask` をチェックします。`O_CREAT | O_EXCL` での作成はアトミックです。取得された各ディスクリプタは `FD_CLOEXEC` を持ちます。`shm_unlink` は新しいオブジェクトのために名前を即座に解放します。古いオブジェクトのディスクリプタとマッピングは、最後の参照が削除されるまでそのページを保持します。ワーカー pthread は、別のスレッドが前のオブジェクトのマッピングを使用している間に、名前をアンリンクしてその下に新しいオブジェクトを作成できます。

ブート 9P プロファイルでは、サービスは最初のアクセス時に `shm` エクスポートをマウントします。`/tmp` と同じ tmpfs プールを使用し、16 ファイルとファイルあたり 64 KiB の共有制限があります。エクスポート名は共有メモリ API を介して利用できます。通常の `/tmp` パスには独自のルートがあります。オブジェクトは再起動まで RAM に保存されます。`sysconf(_SC_SHARED_MEMORY_OBJECTS)` はサポートバージョンを返します。

`make -C os check` は両方のプロファイルでゲストチェックを実行します。[ゲストテスト](src/bin/probes/named_memory.rs) · [POSIX shm_open](https://pubs.opengroup.org/onlinepubs/9699919799/functions/shm_open.html) · [POSIX shm_unlink](https://pubs.opengroup.org/onlinepubs/9699919799/functions/shm_unlink.html)

<a id="безымянные-семафоры-posix"></a>

<a id="posix-unnamed-semaphores"></a>

### POSIX 無名セマフォ

Rustでは、`dcpu32_user::semaphore`から`Semaphore::new(0)`を作成します。一方のプロセスは`wait()`を呼び出し、もう一方は`post()`を呼び出します。Cでは、`<semaphore.h>`をインクルードし、`sem_init`を介して`sem_t`を初期化します。プロセス間交換では、セマフォを書き込み可能な`MAP_SHARED`マッピングに配置し、Cで非ゼロの`pshared`を渡します。オブジェクトは他のプロセスで使用される前に一度初期化してください。

`sem_trywait` は、値がゼロの場合に `EAGAIN` を返します。`sem_timedwait` は `CLOCK_REALTIME` に従って絶対期限を受け入れ、`sem_clockwait` は `CLOCK_MONOTONIC` もサポートします。有効な期限がマイクロカーネルクロック範囲外に落ちる場合、待機は最後に表現可能な瞬間を使用します。期限切れは `ETIMEDOUT` を生成し、待機中に傍受されたシグナルは `EINTR` を生成します。`sem_wait`、`sem_timedwait`、および `sem_clockwait` は、利用可能なトークンを取得する前にキャンセルをチェックし、キュー内でキャンセルできます。カウンタは最大 `SEM_VALUE_MAX` トークンを保存します。`sem_post` でのオーバーフローは `EOVERFLOW` を生成します。

競合がない場合、SDK は CAS を介してカウンタを変更します。ゼロでは、マイクロカーネルは単一のトラップでワードをチェックし、待機を登録します。異なる仮想アドレスを持つエイリアスは、共有物理アドレスを使用します。最初の待機の後、`sem_post` はトラップ内で選択された待機者にトークンを渡すか、キューが空の場合はカウンタをインクリメントします。マイクロカーネルは `SCHED_FIFO` と `SCHED_RR` の現在の優先度を考慮し、優先度が等しい場合はより長く待機した方を選択します。ゲストテストは、ブート 9P プロファイルを含め、`shm_open` を介して共有マッピングを作成します。[Rust SDK](src/semaphore.rs) · [マイクロカーネル](../kernel/src/scheduler/word_wait.rs) · [ゲストテスト](src/bin/semaphore-probe.rs) · [POSIX sem_post](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sem_post.html)

<a id="именованные-семафоры-posix"></a>

<a id="posix-named-semaphores"></a>

### POSIX 名前付きセマフォ

同じプロセスの異なる pthread からの繰り返しの `sem_open` では、ライブラリは同じアドレスを返し、各オープン参照を計上します。`sem_unlink` の後、同じ名前での作成は別のセマフォを生成します。オープン参照は依然として古いオブジェクトのカウンタを制御します。[ゲストチェック](src/bin/probes/named_semaphores.rs)

最初のプロセスは`NamedSemaphore::open(b"/ready", O_CREAT | O_EXCL, 0o600, 0)`を作成し、2番目は`NamedSemaphore::open(b"/ready", 0, 0, 0)`を開きます。一方は`wait()`を呼び出し、もう一方は`post()`を呼び出します。Rustは値がドロップされると参照を解放します。Cは`<semaphore.h>`を介して`sem_open`、`sem_close`、`sem_unlink`、`SEM_FAILED`を提供します。[Rust API](src/semaphore/named.rs) · [C API](include/semaphore.h)

同じオブジェクトの繰り返しのオープンは、プロセス内で同じアドレスを返し、対応する数のクローズを必要とします。`fork` はオープン参照を継承します。`sem_unlink` は名前を即座に解放し、オープン参照は古いカウンタで動作し続けます。同じ名前での新しい作成は別のオブジェクトを取得します。所有者とモードは、実効識別子と `umask` を考慮します。`O_CREAT | O_EXCL` での作成はプロセス間でアトミックであり、最初のマッピングの失敗は作成をロールバックします。

名前は `/` で始まり、最大 255 バイトの単一コンポーネントを含みます。`sem` エクスポートは `shm` や `/tmp` のファイルとは独立して、256 個のセマフォに各 1 ページを確保します。`sysconf(_SC_SEM_NSEMS_MAX)` は 256 を返し、`_SC_SEM_VALUE_MAX` はカウンタの上限を返します。旧版の libc でリンクされたバイナリのプロセスごとの上限は、リンク時の 16 または 32 です。[9P 経由のルート](../9p.ja.md#загрузочное-пространство-имён) · [ゲストテスト](src/bin/probes/named_semaphores.rs)

<a id="динамическая-память"></a>

<a id="dynamic-memory"></a>

### 動的メモリ

`<stdlib.h>` は `malloc`、`calloc`、`realloc`、`reallocarray`、`aligned_alloc`、`posix_memalign`、および `free` を提供します。失敗した `realloc` は前のブロックを保持します。成功したゼロサイズ割り当ては、`free` に渡すことができるポインタを返します。解放された隣接ブロックは合体されます。繰り返しの小さな割り当てのために最大 16 KiB の 1 つの空き領域が保持され、残りの完全に解放された領域はカーネルに返されます。

ゲストのRust`no_std`バイナリは、`#[global_allocator] static HEAP: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;`を宣言することで`alloc`を使用できます。1つのプロセスのスレッドは共有のCおよびRustヒープを使用します。通常の`fork`中、libcは現在のヒープ操作の完了を待ち、アドレス空間をコピーする間ミューテックスを保持します。登録された`pthread_atfork`ハンドラはメモリの割り当てと解放を行えます。[アロケータ](src/allocator.rs) · [Vecを使用したゲストの例](src/bin/heap-probe.rs)

`asprintf` は結果の文字列を割り当て、`getline` と `getdelim` は呼び出しコードによって渡されたバッファを成長させます。最初の読み取りでは、変数 `char *line = 0` と `size_t capacity = 0` のアドレスを渡します。結果のバッファは `free(line)` を介して解放します。`getline` と `getdelim` の戻り値には読み取り区切り文字が含まれ、長さ `asprintf` は終端のゼロを除外します。[stdio ヘッダ](include/stdio.h) · [レコードの読み取り](src/ffi/stdio/line.rs) · [割り当てを伴うフォーマット](src/ffi/stdio/print.rs)

<a id="потоки-каталогов-в-c"></a>

<a id="directory-streams-in-c"></a>

### C のディレクトリストリーム

`opendir("/tmp")` を呼び出し、`readdir` を介してレコードを読み取り、`closedir` を呼び出して終了します。読み取り前に、ディレクトリの終わりとエラーを区別するために `errno = 0` を設定します。`fdopendir` は現在の位置からオープンディスクリプタを受け入れ、成功すると所有権をストリームに移します。`dirfd` は、たとえば相対的な `openat` のために、このディスクリプタを取得することを可能にします。

ストリームはPOSIXサービスを介してレコードをバッチ単位で読み取り、9Pプロファイルでは`Treaddir`を送信する。tmpfsでは、実際のディレクトリ読み取りが`atime`を更新し、レコードを返さずに終端に達した場合も同様である。バッファからレコードを返すと`DIR`はマークを保持する。サービスはディレクトリ位置を不透明な64ビット値としてライブラリに渡す。XSI呼び出し`telldir`と`seekdir`は、バッファをリセットする最初の`rewinddir`まで、同じストリーム内の位置を保持する。C プログラムでは `scandir` でレコードを絞り込み、`alphasort` で現在の `LC_COLLATE` ロケールに従って並べ替えられます。`scandir`の後、各レコードを`free`で解放し、次にベクタ自体を解放する。[ヘッダ](include/dirent.h) · [ストリーム](src/ffi/directory.rs) · [ゲストテスト](src/bin/directory-probe.rs)

<a id="канонический-путь"></a>

<a id="canonical-path"></a>

### 正規パス

ワーカーpthreadでは、`realpath`はプロセスの共有作業ディレクトリから相対パスを解決する。モード`realpath -E`は最後のコンポーネントの欠落を許容し、親ディレクトリの検索権限を確認する。[ゲストチェック](src/bin/semaphore-probe.rs)

Cでは、`realpath("link/../file", NULL)`を呼び出して結果を`free`を介して解放するか、`<limits.h>`から長さ`PATH_MAX`の独自の配列を渡します。Rustでは、バッファを`dcpu32_user::realpath`に渡します。バッファが短い場合、関数は`ERANGE`を返します。成功時、スライスには終端ゼロを含まない名前が含まれます。

POSIXサービスは作業ディレクトリまたはルートからコンポーネントを解決し、`..`を処理する前に検索権限を確認し、9Pを含むファイル層を通じてリンクを展開する。最終エントリは存在しなければならず、末尾のスラッシュはディレクトリを要求する。結果は作業ディレクトリを変更せずに単一のIPC交換で返される。[Rustクライアント](src/client.rs) · [サービス](src/server.rs) · [名前トラバーサル](src/pathname.rs) · [ゲストテスト](src/bin/directory-probe.rs)

`PATH_MAX`は終端ゼロを含めて1024バイトに等しい。`/tmp`では、コンポーネント名は最大255バイトを保持する。ディレクトリの名前変更時には、コンポーネント名が確認される。子孫のフルパスが`PATH_MAX`より長くなる場合、ディレクトリディスクリプタを介してアクセスできる。`getcwd`は、フルパスが利用可能なバッファに収まらない場合、依然としてエラーを返す。[ゲストテスト](src/bin/tmpfs-probe.rs)

<a id="окружение-процесса-в-c"></a>

<a id="process-environment-in-c"></a>

### Cにおけるプロセス環境

`setenv("PATH", "/bin:/usr/bin", 1)`は文字列を現在の環境にコピーする。第3引数のゼロは、変数が既に設定されている場合に以前の値を保持する。`unsetenv`は名前を削除し、`putenv`は`NAME=value`形式の渡された文字列をベクタ`environ`に含める。それは削除または置換されるまでアクセス可能でなければならない。そのバイトを変更すると、直ちに環境が変更される。単一の名前を取る`putenv`変種は変数を削除する。

`getenv`からのポインタは、次の環境変更で無効になる可能性がある。アプリケーションが独自のベクタを`environ`に割り当てる場合、終端`NULL`を持つポインタの配列を渡し、libcがその要素を変更できるようにする。`execv`と`execvp`は現在の`environ`を新しいプログラムに渡す。`posix_spawnp`は現在の`PATH`を使用して実行ファイルを検索し、新しいプログラムの環境は明示的な`envp`から取得される。引数と環境の合計サイズの制限は、新しいプログラムの起動時に適用される。[ヘッダ](include/stdlib.h) · [実装](src/ffi/environment.rs) · [ゲストチェック](src/bin/exec-search-probe.rs)

`secure_getenv`は、イメージ起動時に実UIDと実効UIDが一致し、実GIDと実効GIDが一致した場合に値を返す。POSIXサービスは、成功した`execve`または`fexecve`の後に結果を記憶し、`fork`はそれを継承する。例えば、set-IDで起動されたプログラムは、特権を落とした後も`NULL`を受け取り続ける。サービスに問い合わせできない場合、関数は`NULL`も返し、`errno`を保持する。[識別子スナップショット](src/credentials.rs) · [ゲストチェック](src/bin/exec-target.rs) · [POSIX secure_getenv](https://pubs.opengroup.org/onlinepubs/9799919799/functions/secure_getenv.html)

<a id="идентификация-системы"></a>

<a id="system-identification"></a>

### システム識別

Rustでは、`dcpu32_user::utsname::uname()`を呼び出し、`machine()`または結果の別のフィールドを読む。Cでは、`<sys/utsname.h>`をインクルードし、`struct utsname`のアドレスを`uname()`に渡す。成功時、C関数は0を返し、`errno`を保持する。5つのフィールドはすべてNUL終端文字列を含む。

データは実行中のマイクロカーネルに属する。`sysname`は`DCPU-32`に等しく、`machine`は`dcpu32`に等しく、`nodename`は現在固定名`dcpu32`を持つ。`release`フィールドはmajor.minorペアを含み、`version`フィールドは完全なカーネルパッケージバージョンを含む。[Rust API](src/utsname.rs) · [Cヘッダ](include/sys/utsname.h) · [マイクロカーネルABI](../README.ja.md#abi-загрузочного-образа) · [POSIX uname](https://pubs.opengroup.org/onlinepubs/9799919799/functions/uname.html)

`gethostname`は`uname`と同じソースからノード名を返す。Cでは`<unistd.h>`をインクルードし、Rustでは`dcpu32_user::utsname::gethostname(&mut buffer)`を呼び出す。短いバッファは名前の先頭バイトを受け取り、NULは名前の後に余裕がある場合にのみ書き込まれる。サイズゼロはバッファを変更しない。終端が保証されたバッファには、`HOST_NAME_MAX + 1`バイトを割り当てる。制限は`sysconf(_SC_HOST_NAME_MAX)`を介して利用できる。[POSIX gethostname](https://pubs.opengroup.org/onlinepubs/9799919799/functions/gethostname.html) · [ゲストチェック](src/bin/file-probe.rs)

`gethostid()`は32ビットのゲスト識別子を返す。独自のIDには、イメージのルートに4バイトのリトルエンディアンを含む通常ファイル`/etc/hostid`を追加する。ファイルはUID0に所有され、グループおよび他のユーザーによる書き込みから保護されなければならない。適切なファイルが存在しない場合、IDはFNV-1aを使用してノード名から計算される。Rustでは、呼び出し`dcpu32_user::utsname::gethostid()`は`u32`を返す。[実装](src/utsname.rs) · [POSIX gethostid](https://pubs.opengroup.org/onlinepubs/9799919799/functions/gethostid.html)

<a id="пределы-системы"></a>

<a id="system-limits"></a>

### システム制限

Cでは、`<unistd.h>`をインクルードし、`sysconf(_SC_OPEN_MAX)`を呼び出します。Rustでは、`dcpu32_user::config::sysconf(SC_OPEN_MAX)`を使用し、同じモジュールから`SC_OPEN_MAX`をインポートします。どちらの場合も、現在のプロセスのファイルディスクリプタのソフトリミットが返されます。利用可能な値がない既知のパラメータ、例えば`_SC_V8_LP64_OFF64`は、Rustで`errno`または`Ok(None)`を保持しつつ`-1`を返します。未知の番号は`EINVAL`を返します。[Cヘッダー](include/unistd.h) · [実装](src/config.rs) · [POSIX sysconf](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sysconf.html)

Cの`getrlimit(RLIMIT_NOFILE, &limit)`と`setrlimit(RLIMIT_NOFILE, &limit)`は`<sys/resource.h>`を使用する。Rustでは`dcpu32_user::resource`で利用できる。ソフト制限は、ゼロから制限未満までの番号の範囲を定義する。制限が引き下げられても、既に開いているディスクリプタは動作し続ける。両方の制限の初期値は32である。ハード制限は、実効UID0を持つプロセスがテーブルの容量内で引き上げることができる。子プロセスは`fork`で両方の値を継承し、`exec`はそれらを保持する。POSIXサービスは両方のファイルプロファイルで規則を適用する。[ディスクリプタテーブル](src/descriptors.rs) · [ゲストテスト](src/bin/file-probe.rs)

`RLIMIT_CPU`はユーザー時間とシステム時間の合計を秒単位で制限する。両方の制限の初期値は`RLIM_INFINITY`である。ソフト制限に達すると、カーネルは設定値に対して`SIGXCPU`を一度キューに入れる。ハード制限に達すると、カーネルは`SIGKILL`をキューに入れ、1クォンタム内に両方の制限に達した場合はこれが最初に配信される。制限を引き下げると、既に使用された時間が考慮される。`fork`は制限を継承し、子の時間カウントをゼロから開始し、`exec`は制限と累積時間を保持する。[ゲストテスト](src/bin/clock-probe.rs)

`RLIMIT_FSIZE`は通常ファイルのサイズをバイト単位で制限する。デフォルトでは両方の制限は`RLIM_INFINITY`である。`write`、`pwrite`、`writev`はソフト制限内に収まるデータ部分を書き込む。非ゼロ書き込みの1バイトも収まらない場合、POSIXサービスは`EFBIG`を返し、`SIGXFSZ`を送信する。`truncate(path, length)`と`ftruncate(fd, length)`は、制限を超えた場合、同じエラーを返し、以前のサイズとオフセットを保持する。制限は`fork`で継承され、`exec`で保持される。[ゲストテスト](src/bin/probes/file_size.rs) · [POSIX getrlimit](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getrlimit.html) · [POSIX truncate](https://pubs.opengroup.org/onlinepubs/9799919799/functions/truncate.html)

`RLIMIT_AS`はアドレス空間をバイト単位で制限する。カーネルは、プログラムイメージ、スタック、`PROT_NONE`を持つマッピングを含む、マップされたユーザーページを計上する。ソフト制限を超えると、成長する`mmap`と`malloc`での新しいページの割り当ては`ENOMEM`を返す。制限を引き下げるとマッピングは保持され、`MAP_FIXED`を介したページの置換は増加分のみを消費する。`fork`は制限を継承する。`exec`では、カーネルは初期スタックと引数を含む新しいイメージのサイズを完全に確認する。失敗した`exec`は古いアドレス空間を保持する。[ゲストテスト](src/bin/vm-probe.rs) · [POSIX getrlimit](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getrlimit.html)

`_SC_ARG_MAX`は、セクション[プログラム置換](#замена-программы)の会計規則に従って5128バイトを返します。`_SC_CHILD_MAX`は25を返します。`fork`では、カーネルは同じ実UIDを持つプロセスを数えます。これには、ステータスがまだ`waitpid`を待っている親と子も含まれます。システムサービスは32タスクの共有テーブルのスロットを占有します。プロセス作成時に制限に達すると`EAGAIN`を返します。リクエスト`_SC_VERSION`と`_SC_XOPEN_VERSION`は現在`-1`を返します。[ゲスト引数チェック](src/bin/exec-search-probe.rs) · [ゲストディスクリプタチェック](src/bin/file-probe.rs) · [POSIX limits.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/limits.h.html)

`sysconf(_SC_SPAWN)` と `sysconf(_SC_MESSAGE_PASSING)` は `202405` を返します。`sysconf(_SC_MQ_PRIO_MAX)` は 32 を返し、メッセージ優先度は 0 から 31 までです。`getconf` でも同じ値を取得できます。

`dcpu32_user::config::confstr(CS_PATH)`は`/bin:/usr/bin`を返し、同じパスは`PATH`を指定せずに`execvp`と`posix_spawnp`を介してプログラムを検索する際に使用されます。C呼び出し`confstr(_CS_PATH, NULL, 0)`は終端NULを含む長さを返します。バッファが短い場合、結果は切り詰められてNULで終端されますが、返される長さは完全なままです。ゲストプロファイルにまだないコンパイルフラグセレクタは、`errno`を保持しつつ0を返します。未知のセレクタは`EINVAL`を返します。[C宣言](include/unistd.h) · [POSIX confstr](https://pubs.opengroup.org/onlinepubs/9799919799/functions/confstr.html)

<a id="ограничения-пути-и-дескриптора"></a>

<a id="path-and-descriptor-limits"></a>

### パスとディスクリプタの制限

動作中のpthreadでは、`pathconf`、`fpathconf`、`statvfs`、`fstatvfs`が利用できる。例えば、スレッドはディレクトリディスクリプタから名前制限を学習し、開いているファイルが削除された後にボリュームがスペースを解放したときを確認できる。[ゲストチェック](src/bin/semaphore-probe.rs)

Rustでは`dcpu32_user::config::{pathconf, fpathconf}`を使用し、Cでは`<unistd.h>`を使用する。POSIXサービスは呼び出しプロセスの権限でパスを解決するか、開いているディスクリプタのオブジェクトを使用する。`NAME_MAX`はローカルボリュームの制限から、または9Pサーバー上の`Tstatfs`から取得される。例えば、`pathconf("/tmp", _PC_NAME_MAX)`は255を返す。`PIPE_BUF`はパイプ、FIFO、ディレクトリで利用できる。`MAX_CANON`、`MAX_INPUT`、`VDISABLE`はコンソールディスクリプタを介して利用できる。

`getconf TEXTDOMAIN_MAX каталог`とリクエスト`_PC_TEXTDOMAIN_MAX`は、ドメイン名`gettext`の最大長をバイト単位で返します。サービスは、ディレクトリの`NAME_MAX`からサフィックス`.mo`の長さを減算します。tmpfsでは制限は252バイト、USTARでは97です。[POSIX.1-2024 limits.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/limits.h.html)

`getconf POSIX_ALLOC_SIZE_MIN файл`とリクエスト`_PC_ALLOC_SIZE_MIN`は、通常ファイルデータの割り当て粒度を返す。tmpfsではこれは65536バイト、USTARでは512バイト、exFATではサーバーが`Tstatfs`を介して公開するクラスタサイズである。リクエストは読み取り用に開かれたディスクリプタでも動作する。[POSIX.1-2024 pathconf](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fpathconf.html)

通常ファイルの場合、`_PC_REC_MIN_XFER_SIZE`と`_PC_REC_INCR_XFER_SIZE`はボリュームの粒度を返し、単一のPOSIXリクエストのバッファサイズによって制限される。`_PC_REC_MAX_XFER_SIZE`はそのバッファに収まるステップの最大倍数を返す。`_PC_REC_XFER_ALIGN`は、完全なリクエストのバッファが単一ページ内に収まるようにページ整列を推奨する。例えば、`getconf POSIX_REC_MAX_XFER_SIZE файл`はtmpfsとUSTARで4096バイトを返す。[POSIX.1-2024 limits.h](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/limits.h.html)

セレクタ`_PC_PATH_MAX`、`_PC_CHOWN_RESTRICTED`、`_PC_NO_TRUNC`、`_PC_2_SYMLINKS`はPOSIXサービスの規則を記述する。サポートされていないオプションに対する要求`_PC_ASYNC_IO`は、Rustでは`Ok(None)`を返し、Cでは`errno`を変更せずに`-1`を返す。不明なセレクタ、またはオブジェクト型に適用できない要求は`EINVAL`を返す。

`getconf SYMLINK_MAX /tmp`はNULを含まないリンクターゲットの制限をバイト単位で示す。tmpfsディレクトリの`LINK_MAX`は可能な子ディレクトリの数を考慮し、通常ファイルの場合はボリューム上のエントリ数によって制限される。USTARは1を返す。exFATとTexFATの場合、`pathconf`と`fpathconf`は共有ハードリンク制限2 147 483 647を返す。ファイルサーバーは、リンクの追加がこの制限を超える場合に`EMLINK`を返す。

`FILESIZEBITS`はファイル制限の符号付きビット幅を報告する。tmpfsではこれは18ビットで最大65536バイトである。exFATではビット幅はボリューム上のクラスタ数によって設定された上限から計算される。`_POSIX_TIMESTAMP_RESOLUTION`はナノ秒を返す。tmpfsではこれは1、USTARでは1000000000、exFATでは最も粗いアクセスタイムスタンプに基づく2000000000である。これらの値は、POSIX要件を超えるケースを含む現在のボリュームの境界を反映する。[リクエスト処理](src/config/path.rs) · [ゲストチェック](src/bin/file-probe.rs) · [POSIX.1-2024](https://pubs.opengroup.org/onlinepubs/9799919799/functions/fpathconf.html)

<a id="приоритет-процессов"></a>

<a id="process-priority"></a>

## プロセス優先度

`<sched.h>`からの`sched_yield()`は、プロセッサを次の準備完了タスクに自発的に譲る。他に準備完了タスクがなければ、呼び出しは即座に戻る。Rustでは`dcpu32_user::process::sched_yield`を使用する。遅延はタイマーにキューイングされない。[ゲストチェック](src/bin/fork-probe.rs) · [POSIX sched_yield](https://pubs.opengroup.org/onlinepubs/9799919799/functions/sched_yield.html)

`getpriority`と`setpriority`はCでは`<sys/resource.h>`を介して、`nice`は`<unistd.h>`を介して利用できる。Rustでは3つの関数すべてが`dcpu32_user::resource`にある。セレクタ`PRIO_PROCESS`、`PRIO_PGRP`、`PRIO_USER`はプロセス、グループ、または実効UIDを選択する。識別子0は現在のプロセス、そのグループ、またはその実効UIDを意味する。複数のプロセスの場合、`getpriority`は最小のnice値を返す。Cでは、`-1`の成功結果とエラーを区別するために、`getpriority`または`nice`の前に`errno`をゼロクリアする。[POSIX getpriority](https://pubs.opengroup.org/onlinepubs/9799919799/functions/getpriority.html) · [POSIX nice](https://pubs.opengroup.org/onlinepubs/9799919799/functions/nice.html)

nice値は0から始まり、−20から19の範囲で制限される。小さい数値はより長いクォンタムを与える。実効UID0を持つプロセスはniceを減少させることができ、通常のプロセスは実効UIDがその実UIDまたは実効UIDと一致するターゲットに対してniceを増加させることができる。`fork`はniceを継承し、`exec`はそれを保持する。クォンタムは2400から18000µsであり、最も近いタイマー期限がそれを短縮する可能性がある。[プロセス選択規則](../kernel/src/scheduler/process.rs) · [クォンタム計算](../kernel/src/scheduler/clock.rs) · [ゲストテスト](src/bin/clock-probe.rs)

DCPU-32拡張`resource::adjust_priority`は`renice`をサポートする。UID0を含む明示的な識別子を受け入れ、各プロセスの現在のniceにその量を加算する。通常の呼び出し元の場合、その実UIDまたは保存UIDはターゲットプロセスの保存UIDと一致しなければならない。カーネルは最初の変更前にすべての選択されたプロセスの権限を確認する。[reniceコマンド](../programs/README.ja.md#измерение-времени-команды) · [カーネルABI](../README.ja.md)

<a id="состояние-процессов"></a>

<a id="process-state"></a>

## プロセス状態

`dcpu32_user::process::snapshot(&mut rows)`はアクティブで終了したがまだ回収されていないプロセスのスナップショットを返す。カーネルは最大32エントリを返す。実効UID0を持つプロセスはすべてのPOSIXプロセスを参照できる。それ以外の場合、観察者の実効UIDは観察されるプロセスの実UIDまたは実効UIDと一致しなければならない。専用IPCアドレスを持つサービスタスクはPOSIXプロセスリストに含まれない。

`comm`は、最後に成功した`exec`の`argv[0]`から最大32バイトを格納する。`fork`は名前を継承し、イメージから起動する場合は入力ELFファイルの名前が使用される。スナップショットには、プロセス、グループ、セッション識別子、実効および実UIDとGID、状態、制御端末フラグ、nice、ライフタイム、CPU時間が含まれる。POSIXサービスは呼び出しを確認する際に資格情報を渡す。`exec`ではカーネルがプロセスイメージとともにそれらを公開する。バッファは最初の書き込み前にチェックされる。[エントリABI](../abi/src/process.rs) · [スナップショット規則](../kernel/src/scheduler/process.rs) · [psユーティリティ](../programs/src/bin/ps.rs)

`dcpu32_user::process::snapshot_with_memory(&mut rows)` はさらに `virtual_kib` を埋める。KiB 単位のサイズには、`PROT_NONE` を持つページを含む、マップされたすべてのユーザーページが含まれる。終了後にアドレス空間を持たないプロセスの場合、サイズはゼロである。通常の `snapshot` はページテーブルウォークを省略する。[カーネル会計](../kernel/src/dcpu32/memory.rs) · [ゲストテスト](src/bin/vm-probe.rs)

`dcpu32_user::process::snapshot_with_start_time(&mut rows)` は Unix エポックからのマイクロ秒単位で `started_realtime_us` を返す。カーネルは初期タスクの起動時と `fork` 時にこの時刻を記録する。その後の `exec` とシステムクロック調整はタイムスタンプを保持する。開始時刻の形式はページテーブルウォークを省略する。

`dcpu32_user::process::snapshot_long(&mut rows)` は作成時刻、メモリサイズ、およびフラグと待機カテゴリ付きの `detail` を返す。ロングエントリには開始時刻形式の 96 バイト、続いて KiB 単位の 32 ビット仮想メモリサイズ、フラグバイト、カテゴリバイト、2 つのゼロバイトが含まれる。`WaitChannel` は IPC、遅延サービス応答、UART、子プロセスの終了または状態変化、タイマー、シグナル、ジョブ停止を区別する。[コードとフラグ](../abi/src/process.rs)

<a id="дескрипторы-и-исполняемый-образ-в-procfs"></a>

<a id="descriptors-and-executable-image-in-procfs"></a>

### procfs 内のディスクリプタと実行可能イメージ

`/proc/self/fd` は呼び出しスレッドの使用中のディスクリプタを一覧表示する。`readlink` はファイル名と削除後の接尾辞 ` (deleted)` を表示する。`open` はオブジェクトへのアクセス権を再確認する。通常ファイルの場合、独自の位置を持つ新しいオープン記述を作成する。`/proc/<pid>/exe` は成功した `execve` または `fexecve` の後に現れ、実行可能ファイルを保持する。エミュレータ起動時に直接メモリにロードされたイメージは、ファイルシステムからの最初の `exec` の後に参照を取得する。ゲストスクリプトはコマンド `make -C os linux-proc-check` で起動される。[POSIX サービス](src/server/proc_links.rs) · [ゲストチェック](src/bin/linux-proc-probe.rs)

<a id="маршруты-через-af_netlink"></a>

<a id="routes-via-af_netlink"></a>

### AF_NETLINK 経由のルート

アプリケーションは `socket(AF_NETLINK, SOCK_RAW, NETLINK_ROUTE)` を開き、`nl_pid = 0` でカーネルアドレスに要求を送信し、`recvfrom` で応答を読み取る。`SOCK_DGRAM` も利用可能である。`RTM_GETLINK`、`RTM_GETADDR`、`RTM_GETROUTE` の要求を `NLM_F_DUMP` とともに用いると、イーサネットインターフェース、その IPv4/IPv6 アドレス、ルートを一覧表示する。マルチパート応答の最終メッセージは型 `NLMSG_DONE` を持つ。特定のアドレスへのルートを要求するには、`RTA_DST` を渡す。

POSIX サービスはルートまたはアドレスの変更時に呼び出しスレッドの `CAP_NET_ADMIN` を検査する。ネットワークサーバーは `RTM_NEWADDR`、`RTM_DELADDR`、`RTM_NEWROUTE`、`RTM_DELROUTE` を動作中の smoltcp テーブルに適用する。`NLM_F_ACK` フラグ付きの変更の結果は `NLMSG_ERROR` メッセージで届き、成功時はゼロコード、エラー時は負の errno となる。

このプロファイルはメインルーティングテーブル、到達可能なゲートウェイ経由のユニキャストルート、データグラムごとに 1 つの要求をサポートする。アクティブな TCP リスナーを持つ状態でアドレス集合を変更すると `EBUSY` を返す。すでに割り当てられたアドレスのプレフィックス長の変更は可能である。Netlink 自身のマルチキャストグループはまだ利用できない。ゲストの例はコマンド `make -C os linux-netlink-check` で起動される。[ゲストコード](../net/examples/network-route-probe.rs) · [ネットワークサーバー内のハンドラ](../net/src/ninep/route.rs)
