English · [Русский](pmwin.ru.md) · [简体中文](pmwin.zh-Hans.md) · [日本語](pmwin.ja.md)

<a id="presentation-manager-в-dcpu-32"></a>

# Presentation Manager in DCPU-32

The native Rust module PMWIN uses the names and ordinals of OS/2 1.10 (4.99). The original PMWIN.DLL from `Disk04.img` has SHA-256 `26bd7c68fe20bf6036473215fbb80ec4615b934be784be7848667f1612edc977`. The [list](pmwin-exports.tsv) enumerates 321 named exports from the resident and non-resident tables. The native DLL exports 314 names. A dash in `native_entry` marks one of the seven 16-bit internals described below. The function contracts are described in [Microsoft OS/2 Programmer’s Reference, Volume 2](../docs/os_2/Microsoft_-_OS2_Programmers_Reference_Volume_2_Version_1.1_1989.pdf).

The [native DLL](win-user/examples/pmwin.rs) manages the HAB and HMQ, sends and filters messages, and returns the time and pointer position. The application passes the thread context and a QMSG buffer. The graphics server issues the HMQ via `/dev/pmqueue`. The queue is bound to the thread and the open file description, and the sender addresses it by HMQ. The server records the time and pointer position on send. A zero size selects ten entries. Reading with PM_REMOVE removes the selected entry while preserving the order of the rest. WinGetMsg waits for a suitable message and returns FALSE after receiving WM_QUIT. WinWaitMsg waits for a suitable new message since the last queue scan, preserving messages for reading. According to the behavior of build 4.99, WinTerminate returns success and leaves the queue accessible until WinDestroyMsgQueue.

WinSystemShutdown starts a PM shutdown round through the graphics service. It queues a system WM_QUIT for each participating message queue in sequence, waiting for the queue to close or acknowledge the request. WinCancelShutdown can acknowledge the current round or suppress system WM_QUIT for future rounds. Application-posted WM_QUIT messages remain in the queue. Following the PMSHELL contract, the initiating queue receives completion message 0x0054 after the last acknowledgement. Queues with desktop windows are selected in the desktop stacking order at the start of the round, followed by queues without desktop windows. Acknowledging a pending shutdown lowers and deactivates the active window when it belongs to the acknowledging queue.

WinSetQueueProc registers a callback in the thread that owns the queue. WinSendQueueMsg waits for its result and uses the existing 9P send endpoint when another thread owns the queue. WinDispatchMsg calls the queue procedure for messages posted without a window handle. The native WinQueueWndProc accepts the queue handle as its endpoint. For application messages WinDefQueueProc sends to the queue's top-level desktop windows. A null callback disables that queue's procedure until the queue is recreated.

EngCreateRectRgn, EngSetRectRgn, EngOffsetRgn, EngGetRgnBox, EngRectInRegion, EngCombineRgn and EngDestroyRgn share the PMGRE region operations. The native calls take an explicit Gpi context. Region handles belong to the device that created them. For EngCombineRgn an omitted source refers to the destination region.

EngGetClipBox, EngIntersectClipRect and EngExcludeClipRect use device coordinates with inclusive right and top edges. An empty clip returns zero bounds. The caller supplies region storage for the first rectangle edit of an unselected clip. EngGetClipRgn returns the selected region, and EngSetClipRgn releases the prior handle when replacing or clearing the selection. The returned complexity describes the effective clip, which follows the window visibility supplied by the graphics service over 9P.

EngTextOut draws at the supplied position with the selected GPI font. EngSetTextColors updates foreground and background, and EngGetTextColors reads the character colors. EngGetTextExtent returns the width and height from the GPI text box. EngGetFontAttributes returns six measurements from the current font metrics. Native text calls receive a byte slice in EngineString. A presentation space without a selected font uses the system font.

EngCreateBitmap returns a bitmap in caller-owned storage. The two allocation flags use the same native raster storage. EngSetBitmap exchanges the application slot with the bitmap selected in the memory context. EngGetBitmapParams returns dimensions and depth, and EngDeleteBitmap releases the bitmap in the slot. EngSetBitmapBits and EngGetBitmapBits transfer bottom-up rows from row zero. An explicit bitmap supports transfers before selection. An omitted bitmap uses the current device bitmap.

EngBitBlt copies from a source context in device coordinates using the requested raster operation. Copies within one context use caller-provided scratch storage to preserve overlapping source pixels. EngPatBlt applies a source-independent raster operation to the device rectangle. Both act through the PMGRE raster and its active clip.

EngCreateDC opens the display raster through the desktop’s 9P endpoint. A live reference device selects a memory context backed by caller storage. EngDeleteDC closes the owned context and returns any selected bitmap through the supplied slot. EngGetVisRgn copies the graphics service’s window visibility into a caller-owned region. EngSetVisRgn and EngSetDCState follow the original return-only behavior.

EngSetDCOrg sets the device origin and EngGetDCOrg returns it. The origin translates drawing into the backing raster. Engine clip coordinates and application regions stay in device coordinates. Window reads and writes translate through the same 9P raster port.

EngSetProcessControl updates display output, model bounds, correlation and screen bounds according to a mask. EngGetDCBounds returns the accumulated inclusive screen rectangle and resets it to the empty-bounds sentinel. Screen bounds use the requested geometry before clipping and still accumulate with display output disabled.

EngSetFillColor selects the color and restores a solid pattern. EngSetFillPattern selects bitmap set 64. Repeated calls keep its first bitmap binding, and a null bitmap returns zero while preserving the previous pattern. EngSetPointer sets or clears the device’s monochrome pointer with a hotspot through the 9P graphics service. WinQueryPointer continues to report the window manager’s pointer handle.

In the reference build, WinResetHang, WinQuitApp, DebugInput, DebugOutput, DebugCurPos and DebugCls return success directly. WinDebugBreak delivers a POSIX SIGTRAP to the calling guest thread.

WinSyncStartPgm executes the supplied path through the POSIX namespace, passes the specified argument and environment vectors, and waits for the child to terminate. It returns success after a successful launch even when the child exits with a nonzero status.

WinLoadVkeyGlyphXlateTbl loads a virtual-key or glyph table from an OS/2 resource via its POSIX file descriptor. The native layout starts with system tables. WinSetVkeyGlyphXlateTbl exchanges the selected table, and WinQueryVkeyGlyphXlateTbl returns the selection. WinVkeyToScanID searches the base layer of the selected virtual-key table. Native callers own loaded tables and keep them alive while selected.

WinLoadCharXlateTbl builds a system code-page table or loads a character table resource through a POSIX descriptor. WinSetCharXlateTbl exchanges the character table in the caller’s selection slot and returns the previous table. WinQueryCharXlateTbl reads that slot. A loaded table maps glyph IDs to its code-page characters and reports unmapped glyphs.

WinVkeyGlyphCharXlate translates native keyboard messages through the selected virtual-key, glyph and character tables. Each input stream keeps scan state and pending dead-key composition in its KeyboardTranslation. The caller supplies any dead-key combinations that apply to its layout.

WinMsgSemWait and WinMsgMuxSemWait wait on POSIX descriptors that become readable when the caller’s semaphore clears. They leave the event available to its consumer and handle synchronous PM messages from other threads through the queue’s 9P endpoint. The multiplexed call returns a zero-based index and accepts up to 15 descriptors.

PMWIN local heaps use process-owned storage with a stable flat base address. WinCreateHeap accepts the initial size, growth and upper limit. WinLockHeap returns the base, and the native heap resolves each allocation handle to its current byte range. WinAvailMem reports the largest available block and can coalesce free blocks or compact a movable heap. WinReallocMem preserves the existing bytes while growing through a separate allocation. WinFreeMem checks the supplied size when size validation applies.

FSRSemEnter and FSRSemLeave use a caller-owned FsrSemaphore with recursive PID and TID ownership. FsrSemaphore::new selects blocking or immediate acquisition. A semaphore in shared RAM can be used by multiple processes. FSRSemExit releases all acquisitions held by the calling process. FSRSemCheck returns all bits set when free, zero for the current thread, or the owner identity in the native return word. AABAllocReg reserves consecutive register indices before the first AABGetReg or AABSetReg call. The POSIX thread-specific register values start at zero, and AABSetReg returns the previous value.

WinSaveWindowPos stages a window-position array during WM_ADJUSTFRAMEPOS. A frame procedure receives a temporary handle and may submit one nonempty array. WinSetWindowPos and WinSetMultWindowPos apply the frame and saved sibling positions in the same 9P batch.

The standard frame sends WM_OWNERPOSCHANGE to its ownership hierarchy in the same graphical session and under the same structural parent. Across queues, 9P carries the position records to the destination thread and returns the modified position to the sender. The callback receives the owned window’s current position and the root frame’s proposed placement. Standard owned frames follow the root frame’s top-left displacement unless they have the no-move-with-owner style. They follow show, hide and frame-state transitions. WM_QUERYFRAMEINFO reports these policies and whether the frame can be activated. A primary-button press on the frame itself activates it.

In build 4.99, WinTerminateSystem returns success directly and WinProfControl returns without acting on its argument.

WinInitializeSystem starts PM once per graphics session. WinScreenSwitch selects text or graphics output through /dev/hgcctl and preserves the windows. WinLockStartInput suppresses hardware input until the caller or designated process releases the startup lock. WinQueryHungProcess reports the PID and TID of the oldest unobserved hardware input pending for at least 100 ms. LoadModuleHandle retains an existing native shared object handle until the corresponding dlclose.

AbnormalProcessExit belongs to the original 16-bit process exit path. The POSIX service notifies the graphics service on guest process exit and exec, which already releases that process’s windows, queues, locks and graphics resources.

WinCatch, WinThrow, ValidateSelector, GetScreenSelector, IdentifyCodeSelector and _WinSetErrorInfo are 16-bit internals. They capture or restore x86 execution state, inspect segment selectors, or record the segmented stack. They are outside the native DCPU-32 ABI.

The graphics service allocates HWNDs for object windows via `/dev/pmqueue` and associates them with the HMQ. The application registers a private class via WinRegisterClass and reads its description via WinQueryClassInfo. WinCreateWindow creates an object window from the registered class and calls its window procedure with WM_CREATE and WM_ADJUSTWINDOWPOS. WinQueryWindowPos reads the graphics service snapshot for a window in this queue or another. The snapshot includes geometry, visibility, frame state and the preceding window in Z-order. The top window reports HWND_TOP. WinQueryWindowRect returns client bounds for windows in other queues and for the desktop. WinDispatchMsg passes a message from the QMSG to the window procedure and returns its result. WinDestroyWindow notifies the parent and children via WM_DESTROY. The service revokes the HWNDs of the subtree and deletes messages addressed to it.

WinPostMsg directs a message to the window's queue, and with a zero HWND uses the current thread's queue. WinGetMsg and WinPeekMsg select messages of the specified window and its child windows. WinCreateWindow supports private classes without additional class data, object windows, desktop windows and child windows. A child can be created under a parent in another queue of the graphical session. Its messages remain on the queue that created it. The insertion handle may name a sibling as well as HWND_TOP or HWND_BOTTOM.

WinSetWindowPos runs the request on the owning thread when the window is in another queue of the graphical session. Its window procedure can adjust the placement through the ordinary window messages. WinSetWindowPos and WinShowWindow store geometry, order and visibility in the graphics service registry. WinIsWindowVisible takes ancestor visibility into account. Visible windows with an invalid region receive WM_PAINT after posted messages and timers. WinInvalidateRect clips the region to the window bounds, and WinQueryUpdateRect returns its bounding rectangle. With the child-window flag, WinInvalidateRect converts the region into the coordinates of each visible descendant. WinValidateRect supports validating the entire window region and, with the same flag, the entire subtree.

WinSetMultWindowPos updates windows with the same parent as one graphics service operation. Large arrays travel over 9P in chunks. SWP_ACTIVATE and SWP_DEACTIVATE use the existing frame focus change. A frame keeps dependent frames above it, and an explicit SWP_ZORDER takes priority over the default rearrangement. Window procedures can adjust positions before the service applies the batch and receive notifications after the entire update is visible. A batch can span processes within a graphical session. The graphics service authenticates the sending queue and checks that every window still has the expected parent before applying the batch. Each window runs its adjustments on its own thread and returns position data through 9P. When a window without CS_SIZEREDRAW is resized, WM_CALCVALIDRECTS can specify which pixels to copy through alignment flags or two rectangles. The graphics service copies clean backing pixels and invalidates the newly exposed area and any translated damage. CVR_REDRAW requests a full repaint. For WS_SYNCPAINT, WinSetWindowPos and WinSetMultWindowPos deliver pending paint after the position notifications. WinInvalidateRect delivers synchronous paint to eligible windows before returning.

WinIsWindow checks the validity of an HWND, and WinIsChild checks membership in a subtree, including the window itself. WinMapWindowPoints obtains the offset from the server tree and converts coordinates according to the rules for signed low words of OS/2 4.99. WinWindowFromPoint takes visibility and window order into account, searches among immediate children or all descendants, and can lock the found HWND. These queries work before the HMQ is created. A descendant search consults WM_HITTEST for windows registered with CS_HITTEST. HT_TRANSPARENT continues the search behind the window. An immediate-child search uses geometry.

WinLockWindow maintains a per-process lock count for an HWND. WinQueryWindowLockCount returns the total count. Another thread of the same process can release a lock, and process termination releases its locks. WinDestroyWindow sends WM_DESTROY and then waits via POSIX poll until the graphics service can delete the subtree. While waiting, new locks on that subtree are rejected.

WinQueryWindow finds the parent, the top and bottom immediate child, and neighbors in the current Z-order. The graphics service can lock the found HWND in the same request. WinCreateWindow accepts an owner from any queue of the graphical session. WinSetOwner can clear the association or assign an owner from the window’s own queue. QW_OWNER returns the stored HWND, including the case where the owner has already been destroyed. QW_FRAMEOWNER searches among the owner's live ancestors for a window with the same parent. QW_NEXTTOP and QW_PREVTOP cycle through visible, enabled frames in the ALT+ESC enumeration order. The search walks siblings in Z order and visits owned frames immediately after their normalized owner. From HWND_DESKTOP, QW_NEXTTOP starts at the first frame and QW_PREVTOP returns NULL.

WinSetParent moves a window to the top of its new parent's children and preserves its local coordinates and owner. Setting the current parent preserves Z-order. The graphics service keeps the hierarchy across queues and routes WM_DESTROY for each descendant to its own window procedure when an application destroys the subtree.

WinQueryClassName copies the class name into the buffer with a terminating NUL. For zero length, the caller provides space for the full name. WinQueryWindowProcess obtains the PID and TID of the thread that owns the window's current queue. For the desktop and the object window, the PID of the graphics service and the TID of its main thread are returned.

WinIsWindowEnabled reads the window's own WS_DISABLED bit. WinEnableWindow changes this bit and synchronously sends WM_ENABLE to the changed application window, including in another process of the same session. The desktop and the object window also allow the state to be changed. The graphics service preserves its own bits for child windows in the process. A repeated call with the same value leaves the state and message queue unchanged.

WinEnableWindowUpdate changes the visibility of a window and its subtree without WM_SHOW. When restoring the visibility of an application window, the graphics service invalidates its entire client area. While the desktop is hidden, its surfaces do not participate in output.

WinSetFocus changes focus within the desktop and synchronously sends WM_FOCUSCHANGE. WinQueryFocus returns the previous HWND during the loss callback and the new HWND during the gain callback. A window loses focus before WM_DESTROY. WinQueryFocus can lock the returned HWND.

WinFocusChange uses the same focus transaction and sends the flags in the high word of WM_FOCUSCHANGE's second parameter. The flags can suppress the focus, selection and activation notifications independently, and can prevent raising the frame. The focus still moves to the requested window when the active frame is retained.

WinSetActiveWindow resolves the target's frame and restores its saved focus, using FID_CLIENT or the frame itself on first activation. WinQueryActiveWindow can lock the active frame. Standard frames and WinDefWindowProc process WM_FOCUSCHANGE and dispatch WM_ACTIVATE, WM_SETSELECTION and WM_SETFOCUS. WinDefWindowProc also validates WM_PAINT damage. WinDefWindowProc returns left and bottom alignment flags for WM_CALCVALIDRECTS, clears the default WM_QUERYWINDOWPARAMS lengths, forwards system commands and accelerator translation to the parent, and posts WM_QUIT for WM_CLOSE. The graphics service routes hardware keys by focus, visibility, enabled state and the active modal window.

WinIsThreadActive returns true when the active frame belongs to the thread identified by the calling anchor. It queries activation through the graphics 9P service without taking a window lock.

WinFlashWindow sends WM_FLASHWINDOW synchronously and returns the window procedure’s result. The standard frame alternates its title bar, or the exposed frame area if it has no title bar, on a 500 ms PM queue timer and requests the desktop alarm for the first five flashes. Stopping cancels the timer and restores ordinary painting. A minimized frame flashes the caption of its default icon.

WinGetMaxPosition reads the current parent size from the graphics 9P service and expands it by the standard frame border on each side. It adds SWP_MOVE and SWP_SIZE to the supplied flags and fills in the position and size fields. The call leaves the frame geometry as it was.

WinGetMinPosition reserves an icon position among sibling frames in a single graphics 9P request. An optional screen point selects the starting cell in the desktop grid, and the search advances if another frame has reserved it. The call returns false when every cell is occupied. Success writes QWS_XMINIMIZE and QWS_YMINIMIZE, sets the minimized style bit, and returns the position and icon size in SWP. Moving the frame and drawing its minimized icon are separate operations.

WinSetWindowPos and WinSetMultWindowPos apply SWP_MAXIMIZE and SWP_RESTORE to standard frames. Maximizing saves the normal rectangle in the QWS restore words and uses WinGetMaxPosition for the new geometry. Restoring reads those words, including changes made by the application. Explicit SWP_MOVE or SWP_SIZE values override the corresponding saved fields. The WM_MINMAXFRAME handler can suppress the default transition. The graphics 9P service validates placement records before applying the frame state and geometry.

SWP_MINIMIZE applies the icon placement through the same batch, including reservations from WinGetMinPosition. While minimized, the frame draws its assigned icon or the default icon and its children are hidden. WinIconTextWndProc (ordinal 196) draws the title in a separate window owned by the frame. The caption uses up to 80 bytes of the title, is centered below the icon and stays within the parent window. Changing the title resizes the caption. WinFlashWindow flashes the caption while the frame is minimized. Restoring the frame hides the caption and returns its children to their previous visibility. Destroying the frame also destroys its caption. The graphics service allocates backing pixels as each PM window is painted.

WinCreatePointer copies a monochrome GPI bitmap into a process-owned HPOINTER. The bottom half holds the AND mask and the top half holds the XOR mask. The masks are scaled to the current system pointer or icon size. WinDrawPointer composites them in device coordinates and respects the presentation space's clip. A standard frame accepts the handle through WM_SETICON, returns it through WM_QUERYICON and redraws an already minimized frame when the icon changes. Passing zero to WM_SETICON restores the default icon. WinDestroyPointer releases the process's handle.

WinSetPointerPos and WinQueryPointerPos use the graphics service pointer position. Coordinates are measured from the lower-left corner of the screen. WinSetPointerPos clamps them to the screen edges and takes the current pointer confinement region into account.

The native WinLoadPointer takes a borrowed POSIX file descriptor for an OS/2 NE resource module and the numeric resource ID. It loads monochrome RT_POINTER resources with IC or PT headers, preserving the hotspot and scaling the masks to the system icon or pointer size. The descriptor's offset is preserved, and the caller can close it after loading. WinQueryPointerInfo copies the hotspot, size category and both masks into a caller-owned PointerImage. Its bitmap() method exposes the masks as a GPI bitmap, which remains available through the copy after WinDestroyPointer.

WinQuerySysPointer accepts the 19 SPTR identifiers supported by PM Build 4.99. It returns a shared handle for fLoad FALSE and a process-owned copy for fLoad TRUE. WinDestroyPointer releases the copy. Both kinds of handles work with WinQueryPointerInfo, WinDrawPointer and WM_SETICON. The built-in monochrome shapes use the desktop's pointer or icon dimensions.

WinShowPointer changes the desktop-wide visibility level through the graphics 9P service. Hiding increments it and showing decrements it. Showing at zero returns false and leaves the level at zero. WinQuerySysValue with SV_POINTERLEVEL reports the same level to every process on the desktop. On Hercules, the service takes over the desktop pointer after the first successful level change or pointer selection. It draws the selected pointer at level zero and restores the underlying pixels before processing input, drawing or screen reads. The SDL Hercules monitor suppresses its host cursor while the guest manages the pointer and the monitor has mouse focus.

WinSetPointer selects a system or application pointer for the desktop. The graphics 9P service keeps the selected masks and hotspot, so destroying the application handle leaves the selection in place until it is replaced. WinQueryPointer returns the selected handle even while the pointer is hidden. For a selected application pointer, the originating process sees its own handle and other processes receive a shared handle valid for the current selection. WinSetPointer with zero clears the selection independently of the visibility level.

WinCreateAccelTable makes a process-owned copy of an ACCELTABLE record, including the code page. WinLoadAccelTable reads an RT_ACCELTABLE resource from an OS/2 NE file using a borrowed POSIX descriptor and preserves the descriptor offset. WinCopyAccelTable reports the required byte count for a null output pointer and copies up to the supplied capacity otherwise. WinDestroyAccelTable releases the handle.

WinSetAccelTable binds a table to the current queue for a zero window handle, or sends WM_SETACCELTABLE to the specified frame. WinQueryAccelTable reads the binding. WinTranslateAccel explicitly converts a matching WM_CHAR message to WM_COMMAND, WM_SYSCOMMAND or WM_HELP in place and preserves its timestamp and coordinates.

WinGetMsg and WinPeekMsg translate hardware keyboard input through WM_TRANSLATEACCEL in the receiving process. The focus window can handle the message first, followed by the active frame and then the queue table. The graphics 9P service supplies the keyboard origin when PMWIN requests it. Application-posted WM_CHAR messages retain their original contents. A peek without removal leaves the original event queued.

WinLoadString and WinLoadMessage read RT_STRING and RT_MESSAGE from an OS/2 NE file through a borrowed POSIX descriptor. They select one of sixteen entries from the resource block, copy at most the buffer capacity minus one byte, and append a null byte. A missing block or zero capacity leaves the buffer intact. Neither call changes the descriptor offset.

WinSubstituteStrings expands %0 through %9 by sending WM_SUBSTITUTESTRING, with the digit as the first parameter. A null result keeps the placeholder, an empty string removes it, and %% produces a single percent sign. The result is truncated to leave room for a null byte. Across message queues, the graphics 9P service copies the replacement bytes from the receiving process.

WinSetLastError replaces the presentation thread’s 32-bit error ID and returns the previous value. WinGetLastError returns that value and clears it. These calls use the calling thread even when HAB is zero. WinQueryWindowPos records PMERR_INVALID_HWND with error severity when the window handle is invalid.

WinGetErrorInfo returns a new block containing the thread’s latest detailed PM diagnostic. The native header uses 32-bit fields. The table stores 16-bit offsets to messages, measured from the start of the block. The numeric error ID has its own lifecycle, so reading or replacing it preserves the detailed diagnostic. WinFreeErrorInfo releases a block owned by the calling thread. WinQueryWindowPos supplies three messages when it records PMERR_INVALID_HWND.

WinWindowFromID searches among immediate children and, when IDs match, returns the topmost window in the current Z-order. WinBeginEnumWindows preserves the original order of children. A zero HWND selects desktop windows. WinGetNextWindow skips destroyed HWNDs and locks each returned window until WinLockWindow is called with FALSE. After a zero result, the next call restarts the traversal of the same snapshot. The graphics service stores up to 16 snapshots per session. WinEndEnumWindows releases the snapshot. Process termination releases its snapshots and locks.

WinCalcFrameRect sends WM_CALCFRAMERECT to the target window procedure to convert a frame rectangle to a client rectangle or back. Between message queues, the graphics 9P service copies the rectangle into the receiver and returns any edits even when the procedure returns FALSE.

The built-in WC_FRAME class accepts the class constant and the name "#1". Its rectangle calculation uses the system border, title-bar and alignment metrics.

WinFormatFrame finds existing standard controls by their FID identifiers in the 9P window tree. It calculates their positions and sizes and returns up to the requested number of SWP records. The optional client rectangle is calculated even when the record capacity is zero.

WinCreateStdWindow creates a frame and an optional client window. It creates the requested sizing border, title bar, system menu, min/max box and scroll bar windows with standard FID identifiers, and applies the layout on frame resize. The title is accessible through the PM window text functions.

WinTitleBarWndProc handles both WC_TITLEBAR windows and the standard frame's title bar. TBM_QUERYHILITE and TBM_SETHILITE read and change its highlight state. A standard frame updates that state on activation. Pressing the title bar requests frame tracking, and double-clicking posts a system command to maximize or restore its owner.

WinSizeWndProc handles the standard frame's sizing border. The inner area is transparent to pointer hit testing. Sides and corners supply the tracking direction and select the corresponding resize pointer. A standard frame asks its window procedure for TRACKINFO with WM_QUERYTRACKINFO before moving or resizing, so a subclass can change the limits or decline the operation.

On WM_MOUSEMOVE, WinDefWindowProc selects the standard arrow. Entry fields propose a text pointer and sizing borders propose a resize pointer. A control sends WM_CONTROLPOINTER with its ID and proposed handle so its owner can return a different pointer. The default reply returns the proposed handle.

WinDesktopWndProc and WinDesktopWndProc2 share the desktop procedure. WM_PAINT fills the damaged area with SYSCLR_BACKGROUND. Moving the pointer onto the exposed desktop selects the standard arrow when no window owns the input.

WinFrameWndProc exposes the same procedure used by WC_FRAME. WM_UPDATEFRAME recalculates the placement of existing frame controls and the client after controls are added or removed, then updates pending paint. WM_QUERYBORDERSIZE writes the border dimensions to a POINTL in the current process.

For native frame layout, WM_QUERYFRAMECTLCOUNT supplies capacity for the standard controls and WM_FORMATFRAME writes the actual SWP records, with the client last. The frame offers the client the opportunity to supply the layout. Resizing and WM_UPDATEFRAME apply the returned positions in one 9P batch. The output array and the input rectangle stay in the local window procedure call.

WinCreateFrameControls creates the standard children of a window on the current thread using native FrameCreateData (FRAMECDATA). The children start with zero size. Repeated calls create additional children. WinCreateWindow for WC_FRAME accepts the same data and supplies the usual title, system menu, min/max box and sizing border when its control data is null. FCF_MENU loads the menu resource. FCF_ICON and FCF_ACCELTABLE load the corresponding resources from the same POSIX descriptor and resource ID. Each frame owns the image and accelerator table it loads. Missing optional icons and accelerators leave the frame usable.

WinMultWindowFromIDs returns the bottommost window for each ID and counts all matching immediate children, including duplicates. WinRegisterClass allows the size of each window's data to be specified. The graphics service stores it until the HWND is destroyed and checks byte-offset bounds for USHORT, ULONG and the WinSetWindowBits mask. QWS_ID changes the ID in the search tree. QWL_STYLE is tied to window visibility. QWL_HMQ reads and changes the window’s message queue. WinSetWindowULong and WinSetWindowBits accept a live destination HMQ in the same POSIX process. New messages and destruction follow the new queue. Messages already posted and timers already started remain in the original queue, which can dispatch them and cancel its timers. A pending synchronous call or overlapping destruction can make reassignment return busy.

Moving, shrinking, hiding or destroying a child window invalidates the exposed portion of the parent. When moving without resizing, a previously clipped portion of the child window also becomes invalid if it falls within the visible area. SWP_NOREDRAW suppresses invalidation from position and visibility changes.

WinFillRect fills a half-open rectangle with a color from the logical table. WinInvertRect inverts the pixel bits. Both functions work in device coordinates, respect HPS clipping and preserve its attributes.

WinDrawBorder paints the sides of a half-open device rectangle and optionally its interior. It supports pattern copy, pattern XOR, destination inversion and the current area mix. DB_STANDARD scales the widths by the desktop border metrics. DB_DLGBORDER uses dialog metrics and the active or inactive title color. Drawing respects the HPS clip and preserves its current position and drawing attributes.

WinDrawText formats one line within a world-coordinate rectangle using the current GPI font. DT_QUERYEXTENT returns the aligned bounds without painting. DT_WORDBREAK returns the number of source bytes consumed, including spaces after the last word. Mnemonics, halftone, underline and strikeout use the same clipping as the text. Drawing preserves the HPS position and character attributes. Window presentation spaces start with the bundled Hercules raster font. Applications can select another font through GPI.

WinTrackRect moves or resizes an outline with the mouse or arrow keys. TRACKINFO supplies the limits, grid, border widths and keyboard steps. Enter accepts the rectangle and Escape cancels. The graphics service owns the capture and composites the XOR outline independently of the underlying window pixels. WinShowTrackRect keeps a nested hide count, available through SV_TRACKRECTLEVEL. A supplied window HPS supplies additional clipping.

WinSetHook and WinReleaseHook manage application HK_MSGFILTER callbacks on the current thread’s message queue. WinCallMsgFilter invokes the newest callback first and stops at the first nonzero return. Modal dialogs and tracking call the same chain with MSGF_DIALOGBOX and MSGF_TRACK. Destroying the queue discards its filters. System-wide hooks, callbacks in DLLs and other hook types are pending.

WinSetHook and WinReleaseHook also manage HK_INPUT on the current thread’s message queue. WinGetMsg and WinPeekMsg pass the selected QMSG to the newest hook first with PM_REMOVE or PM_NOREMOVE. Hooks can edit the delivered message. A nonzero result stops the chain and retries the selection. With PM_NOREMOVE the original record stays queued, so the retry can select it again. WinWaitMsg only waits for availability.

WinSetMsgInterest calls the current queue’s HK_MSGCONTROL hooks with MCHK_MSGINTEREST, the window, the message class and the requested control. The first hook that handles the call supplies the success value. The hook implements the requested policy. With no handler, WinSetMsgInterest returns zero.

HK_SENDMSG runs in the sender’s thread before WinSendMsg calls a local window procedure or sends a request to another thread. It passes a mutable SMHSTRUCT with the native model and an intertask indicator. Every registered hook runs, newest first. The destination receives the resulting message.

HK_DESTROYWINDOW runs on the window’s own queue after its WM_DESTROY procedure returns and while the HWND is still valid. Descendants belonging to another thread run their hooks when that thread handles the destruction notification over 9P. The reserved callback argument is zero.

WinMessageBox creates a standard modal message box and returns the selected MBID. It uses PM window controls, the stock system icons and the modal queue loop with MSGF_MESSAGEBOX. The dialog supports standard button sets, keyboard navigation, the selected default button, and Cancel on Escape when Cancel is present. Application modality disables the owner during the call. MB_SYSTEMMODAL uses the 9P graphics session’s input restriction and restores the previous system-modal window on return. Hard system modality for MB_ICONHAND and the full system menu remain pending.

WinMessageBoxWndProc exposes the same native window procedure installed by WinMessageBox. A button command returns zero from the window procedure. WinMessageBox returns the selected MBID.

HK_HELP runs the current queue’s help callbacks newest first and stops at the first nonzero result. The callbacks receive the help mode, topic, subtopic and a rectangle in desktop coordinates. F1 uses the default help accelerator after application tables. The window, frame, menu and message-box procedures supply their own context for WM_HELP. WinCallHelpHook invokes the same queue chain directly, using the supplied coordinates or a null rectangle.

The standard button procedure (WinButtonWndProc) handles BM_CLICK, check and highlight state, the default flag and radio-group selection. Push buttons post commands, system commands or help to their owner. Checkbox and radio buttons deliver WM_CONTROL synchronously. Message boxes use the same procedure. A user button sends the local owner BN_PAINT with a borrowed presentation space and the current and previous draw flags. BTNCDATA supplies the initial check and highlight state when a button is created directly or loaded from a dialog template. A checked radio button is a tab stop. Push buttons can draw a bitmap or icon from a native BTNCDATA handle or a #id resource in a loaded dialog. BS_TEXT places the caption below the image. BS_AUTOSIZE fits each axis specified as -1 at creation. BM_AUTOSIZE fits a notebook button to its current contents. Buttons and static labels answer WM_MATCHMNEMONIC from their text. The default dialog handler moves focus on a match, activates an already focused button, and handles Tab, arrow keys, Enter and Escape. Tab and arrow navigation skip hidden and disabled controls. Arrow keys select auto-radio buttons unless BS_NOCURSORSELECT is set.

WinStaticWndProc draws formatted text and mnemonics as well as group boxes, solid rectangles, frames and halftones. Geometric controls return HT_TRANSPARENT when queried with WM_HITTEST.

WC_ENTRYFIELD uses WinEditWndProc for single-line editing. ENTRYFDATA initializes the text limit and selection. The control supports byte-offset selections, change queries, read-only and insert modes, keyboard and mouse editing, and CF_TEXT clipboard transfers.

The focused field uses the session's flashing caret. The caret changes shape for overtype and disappears while text is selected. ES_AUTOTAB advances to the next dialog tab stop when a character appended at the end fills the field.

Entry fields share the session's SV_INSERTMODE setting. EM_SETINSERTMODE returns the previous mode, and the Insert key toggles the setting.

WC_LISTBOX uses WinListBoxWndProc (ordinal 191). The LM messages manage item text and handles, single or multiple selection, search, item height and the top index. Text pointers are accepted only in synchronous calls on the local thread. Case-insensitive search folds ASCII letters. The control reuses PM scroll bars and paints through the window presentation space. Keyboard and pointer input notify the owner through WM_CONTROL. Owner-drawn lists use WM_MEASUREITEM and WM_DRAWITEM.

WC_SCROLLBAR uses WinScrollBarWndProc for standalone horizontal or vertical controls and the scroll bars in a standard frame. The control accepts SBCDATA, SBMs for the range and slider position, and SBM_SETTHUMBSIZE for proportional sizing. It draws through the window presentation space and posts WM_HSCROLL or WM_VSCROLL through the PM queue. Arrow and page clicks repeat using the session's scroll timing values.

WM_QUERYWINDOWPARAMS reads SBCDATA through WNDPARAMS. WPM_CBCTLDATA reports 10 bytes for a standard control and 14 bytes for SBS_THUMBSIZE. WPM_CTLDATA copies up to the supplied capacity. WM_SETWINDOWPARAMS updates the range and position and accepts the extended thumb fields for SBS_THUMBSIZE. WinStaticWndProc2, WinButtonWndProc2 and WinScrollBarWndProc2 enter the same native procedures as their corresponding exports.

For physical pointer input, the graphics service sends WM_HITTEST to windows whose class has CS_HITTEST. A transparent result continues hit testing behind that window. Pointer capture takes precedence and the delivered message retains the original event coordinates and time.

Static image controls display NE bitmap and icon resources loaded by WinLoadDlg or system icons selected by resource number. SM_SETHANDLE and SM_QUERYHANDLE use synchronous process-local handles. WM_ADJUSTWINDOWPOS sizes the control to its image.

Static image resource IDs in dialog templates can be written as `#` followed by a decimal number, or encoded as `0xff` followed by the two little-endian ID bytes. WinCreateWindow accepts both forms for system icons. SM_SETHANDLE returns the supplied handle on success.

WinDrawBitmap draws a borrowed GPI bitmap or a subrectangle into the clipped HPS in device coordinates. It supports stretching, inversion, halftone and the current image colors for monochrome sources. It preserves the HPS attributes and current position. Pass a POINTL destination for native-size drawing and a RECTL for DBM_STRETCH.

GpiLoadBitmap reads RT_BITMAP from an open OS/2 NE resource module without moving the POSIX file offset. The returned GPI bitmap uses the pixel and palette buffers supplied in LoadBitmap and can outlive the descriptor. A zero width or height keeps the original size on that axis. Failed loads preserve the caller’s buffers and output slot.

WinGetSysBitmap creates an independent, writable GPI bitmap from one of the twenty OS/2 1.x system indices. DCPU-32 supplies its own monochrome glyphs for window controls, menus and file views. The caller supplies pixel and palette storage in LoadBitmap and releases the bitmap with GpiDeleteBitmap.

WinBeginPaint accepts a [Paint](win-user/src/pmwin/paint.rs) with a borrowed GPI presentation space sized to the client area of the desktop window or its descendant. For a memory context, the application first selects a bitmap, as in the [guest example](programs/src/bin/pmwin-probe.rs). Via `/dev/pmqueue`, WinBeginPaint takes the update region and restricts drawing to that region. WinEndPaint restores the GPI state and transfers the changed area via 9P and Sysmem in MONO1 format. New invalidation between calls is preserved for the next WM_PAINT. If the transfer fails, the DLL invalidates the area again.

For a raster HPS, wrap an existing GPI presentation space with `Paint::new`, or pass an empty `CachedWindowPs` to `Paint::cached` to let WinBeginPaint open a temporary window HPS. For an HPS from another window, WinBeginPaint translates damage to that HPS and intersects it with the current clip. Drawing goes through the window raster stream. WinEndPaint restores a supplied HPS and releases a temporary one.

The desktop has its own update region. Rectangle and region invalidation add to it, and WinBeginPaint consumes it when opening a desktop HPS. An object window or an unpositioned hidden window can obtain a temporary HPS with an empty clip.

WinInvalidateRegion adds a GPI region to pending window damage. A null region covers the entire client area. With child invalidation enabled, the graphics service clips and translates the region for each affected descendant. It applies the complete 9P upload together. Ready windows in the calling thread with WS_SYNCPAINT receive WM_PAINT before the call returns.

WinValidateRect subtracts a rectangle from the pending update region. A null rectangle validates the whole region. With child validation enabled, the graphics service translates the rectangle into each descendant's client coordinates, including when the starting window is the desktop. WinQueryUpdateRect and WinBeginPaint return the enclosing rectangle. The presentation space clips drawing to the individual damaged rectangles, and WinEndPaint publishes those rectangles to the compositor.

WinValidateRegion subtracts a GPI region from pending window damage. A null region validates the whole area. With child validation enabled, the graphics service translates the region into each descendant's client coordinates. The service applies the request after it receives and validates all rectangle records.

WinQueryUpdateRegion copies a snapshot of the pending update region into the caller's GPI region. It preserves disjoint rectangles and returns the region's complexity. The pending update remains available for WinBeginPaint. The graphics service keeps one snapshot across all 9P reads for the request.

WinExcludeUpdateRegion subtracts pending damage from the presentation space's clip without consuming the update region. A clean window leaves the clip as it is. A completely damaged window produces an empty clip. As with the native GPI clip-edit functions, the caller supplies a GPI region to hold the new clip.

WinLockWindowUpdate suppresses drawing for the target window and its descendants while preserving their visibility. WinBeginPaint consumes pending damage with an empty clip while the lock is held. A competing message queue waits over `/dev/pmsend` and can still dispatch synchronous messages. Passing a null target releases the lock and invalidates shown windows that intersect the screen. The native call returns 1 on success.

WinLockVisRegions holds a recursive desktop lock for the calling message queue. Other queues wait before moving, showing, hiding, reparenting or destroying windows. Drawing, position queries and initial placement of hidden windows continue. The owning queue releases one level per unlock and closing it releases the lock.

The graphics service exposes window device contexts at `/dev/pmwindowdc/<HWND>`. An open file holds one context for its window. Reading the stream returns the current client size, visible region and opaque HDC. Stream commands read and write monochrome spans on the shared compositor surface. Destroying the HWND revokes its context.

WinOpenWindowDC binds a caller-provided `NativeDc` to a window and returns an opaque HDC. Keep that storage alive while using the context. WinQueryWindowDC and WinWindowFromDC resolve the same HDC across threads in its process. GpiQueryDevice returns that HDC when its presentation space is associated. A second open fails while the lease is live. Destroying the window revokes it, and DevCloseDC rejects window device contexts.

The graphics service reserves independent temporary raster leases at `/dev/pmwindowps/<HWND>` for cached presentation spaces. They use the window DC stream format and coexist with an explicit window DC. Closing a temporary fid releases its lease. Destroying the window revokes all of its leases. For a cached window with WS_PARENTCLIP, the stream uses its parent’s visible region in child-local coordinates. Pels outside the child can appear on the screen without changing the parent’s stored pixels.

WinGetPS uses a temporary lease to open a micro presentation space in caller-provided `CachedWindowPs` storage at a stable address. Its page size is the display size. The window’s visible region still clips drawing in client coordinates. Two spaces for the same window can be active together. WinReleasePS returns the space’s lease and clears its storage.

WinGetClipPS uses an explicit clipping profile for its temporary HPS. In build 4.99 the target window is the Z-order reference. PSF_CLIPSIBLINGS and PSF_CLIPUPWARDS exclude windows above it, and PSF_CLIPDOWNWARDS excludes windows below it. PSF_CLIPCHILDREN and PSF_CLIPSIBLINGS combine and take precedence over the parent and directional flags. PSF_LOCKWINDOWUPDATE permits drawing while WinLockWindowUpdate holds the window.

WinGetScreenPS opens a temporary HPS for the whole display in `CachedWindowPs` storage. Pass HWND_DESKTOP or the desktop window handle. Top-level windows do not clip the screen HPS. A desktop update lock suppresses drawing, and WinReleasePS returns the lease.

WinCreateCursor, WinShowCursor, WinQueryCursorInfo and WinDestroyCursor manage the desktop text cursor through the graphics 9P service. The cursor starts hidden. Show and hide update its visibility count, and WinQuerySysValue exposes that count. The cursor can be solid, halftone, framed or flashing. WinBeginPaint temporarily suppresses the cursor of its window and WinEndPaint restores it without changing the count.

The native GPI window raster adapter associates a caller-owned HDC with this stream. It refreshes the client clip at drawing and visibility queries and groups adjacent writes into spans. A presentation space keeps its page settings when the client grows or shrinks.

Window DC reads sample the displayed pixels inside the client clip. When the clip allows a window to draw over a child or sibling, the drawing appears immediately on the screen. A subsequent composition restores the covered window’s stored pixels.

WinScrollWindow shifts retained pixels in the graphics service. It returns the exposed region and its bounds and can add that region to pending paint. With SW_SCROLLCHILDREN it also moves immediate children owned by the calling queue. Scroll deltas and rectangles use PM client coordinates.

WinUpdateWindow calls WM_PAINT synchronously for windows in the caller's queue when their update region intersects the screen and their ancestors' client areas. It visits the parent first, then descendants in Z-order, and checks current damage before each call. If a parent without WS_CLIPCHILDREN still needs repainting, its descendants wait. Window procedures validate their update regions through the usual paint API.

The graphics service checks the PID of the HWND owner and the bounds of the area, preserves neighboring pixels when the surface size is unchanged, and outputs the window on Hercules. A child window's surface follows the geometry and visibility of its ancestors, is clipped to their client areas, and is output in the order of its branch. Closing the window or queue deletes the surface. Buffers use four shared compositor slots, each up to 720 × 348 pixels. WinBeginPaint opens a temporary GPI presentation space through the window’s 9P raster endpoint when the caller provides a Paint backed by CachedWindowPs.

WinSendMsg calls the window procedure directly for a window in the same thread. For a remote HWND, the synchronous call goes through `/dev/pmsend` and returns the window procedure's result. While the sender waits, it services incoming synchronous calls through its HMQ. Such calls bypass the posted-message filter and preserve posted messages in the queue. Between address spaces, the protocol transfers two 32-bit MPARAMs as values.

WinQueryQueueStatus returns masks for new and pending posted messages, synchronous calls, timers and repaints of the current queue. The query does not remove messages and does not change the WinWaitMsg state. Hardware input indicators will appear once it is delivered to the PM queue.

WinInSendMsg determines whether a window procedure is executing inside a synchronous delivery from another thread. The flag is preserved across nested calls and restored after the window procedure returns. The HAB value does not affect the result.

WinQueryVersion returns the value 0x00000A0A observed in PMWIN OS/2 4.99. The call does not require PM to be initialized or a queue to be created.

WinQuerySysValue reads desktop system parameters via the graphics service. Sizes are taken from the device, while the double-click time, button swap and cursor blink rate match the Win32 session settings. WinSetSysValue changes only writable parameters. WinAlarm uses the duration and frequency of the selected signal from these settings and sends the signal through the existing speaker port.

WinQuerySysColor reads system RGB colors. WinSetSysColors accepts a sequential RGB table or index-and-RGB pairs. The graphics service applies the table as a whole, delivers WM_SYSCOLORCHANGE to the desktop's child windows and schedules a repaint after delivery. WinBeginPaint obtains the current palette for GPI, and WinFillRect uses it for system indices. As in the verified OS/2 4.99 build, a call with LCOL_RESET and an empty table preserves the current colors.

WinSetSysModalWindow sets a system modal window in the shared graphical session. Physical keys and mouse buttons during modality go to the PM queue of the modal window or its descendant. The queues of other windows continue to receive application messages. WinQuerySysModalWindow returns the current window and, on request, holds it until WinLockWindow is called.

WinSetCapture pins the pointer to a PM window or thread queue. WinQueryCapture returns the capturing window and, on request, holds it until WinLockWindow is called. When the capture is released, the graphics service re-determines the recipient of WM_MOUSEMOVE from the current pointer position.

WinGetPhysKeyState reads the hardware state by scan code through the graphics service. The high bit indicates whether the key is held down, and the low bit reports a new press and is cleared on read.

WinGetKeyState reads a virtual key from the queue table. WinSetKeyboardStateTable copies the entire 256-byte table between the application and the service. Receiving hardware messages updates the logical keys and buttons. The hardware state is available independently through WinGetPhysKeyState.

WinEnablePhysInput changes whether the desktop queues hardware keyboard and pointer events and returns the previous state. WinIsPhysInputEnabled reads that state from the graphics service over 9P. When input queueing is disabled, physical key state and pointer position continue to update. Application posts and programmatic pointer moves remain available.

WinQueryProcessCP returns the guest PM process default, IBM 437. WinSetCp and WinQueryCp use the queue state held by the graphical service through 9P. Each queue starts at 437 and can select 437, 850 or 1004 independently. WinQueryCpList also includes the pages available for conversion. WinCpTranslateChar and WinCpTranslateString preserve representable characters and substitute byte `0xff` for characters missing from the target page.

The graphics service translates character bytes in hardware WM_CHAR messages into the queue code page. WinCompareStrings uses country-specific collation, and WinUpper and WinUpperChar use the corresponding case mappings. Country zero selects the US profile. Pages 500 and 1004 use the CP850 collation weights where the same characters exist. WinNextChar and WinPrevChar move through the supported single-byte strings and preserve the terminating and starting boundaries respectively.

WinRegisterWindowDestroy changes the window's registration counter. While the counter is positive, WinDestroyWindow synchronously delivers WM_OTHERWINDOWDESTROYED to desktop windows before WM_DESTROY. The message carries the HWND of the window being destroyed.

WinBroadcastMsg sends a synchronous or deferred message to selected windows. The graphics service fixes the recipient list before delivery, and the BMSG_POSTQUEUE mode posts a message with a null HWND to each active queue.

WinQueryWindowTextLength requests the length from the window procedure via WM_QUERYWINDOWPARAMS with the WPM_CCHTEXT flag. When called from another thread or process, the recipient creates WNDPARAMS in its own memory. Only the numeric result is returned over 9P.

WinSetWindowText calls WM_SETWINDOWPARAMS with the WPM_TEXT flag. A cross-process call delivers the string in chunks via POSIX and 9P. The service calls the recipient only after the full transfer, and only the recipient's queue can read the buffer by call identifier.

WinQueryWindowText calls WM_QUERYWINDOWPARAMS with the WPM_TEXT and WPM_CCHTEXT flags. On a remote call, the service collects the text within the requested capacity and returns it to the caller after the window procedure responds.

WinSubclassWindow replaces the window procedure for a single HWND and returns the previous one. The replacement also applies when delivering to another thread's queue of the same process. Registering the class preserves the original procedure for new windows.

WinSendDlgItemMsg finds the child window by ID via WinWindowFromID and synchronously calls its window procedure via WinSendMsg. WinSetDlgItemText uses the same window lookup and passes the string via WinSetWindowText. WinQueryDlgItemText calls WinQueryWindowText for the found window. WinQueryDlgItemShort converts decimal text to a 16-bit value and preserves the numeric prefix when the suffix is invalid. WinSetDlgItemShort converts a signed or unsigned 16-bit value to a decimal ASCII string.

WinQueryWindowPtr and WinSetWindowPtr read and write pointer values in the reserved memory of a window. For the index QWP_PFNWP, the address of the window procedure is stored in the process's own registry.

WinMapDlgPoints converts dialog coordinates to pixels and back. For PM mode with the system font 8×8, the horizontal unit equals a quarter of the character cell width, and the vertical unit equals an eighth of its height.

WinCreateDlg reads a template from a native byte buffer. WinLoadDlg reads it from an OS/2 NE resource through a borrowed POSIX descriptor and preserves the file offset. Both create the window tree through the graphics 9P service, expand substitution markers before WM_INITDLG, and roll back failed construction. Registered classes and the built-in WC_FRAME, WC_STATIC, and WC_BUTTON classes are available for this path.

WinProcessDlg dispatches the existing PM message queue while the dialog is modal and restores the owner window if it disabled it. WinDismissDlg hides the dialog and records its result, including during WM_INITDLG. WinDefDlgProc dismisses on WM_COMMAND using the command ID. WM_QUIT returns DID_CANCEL and is posted back to the queue. WinDlgBox loads the dialog from an NE resource, runs the modal loop, and destroys the resulting window.

The Rust PM menu parser reads version 0 templates from bytes or from NE resources of type RT_MENU. It retains each submenu's code page, reads the packed item flags and labels, and checks nested lengths and item counts before returning the template.

WinCreateMenu creates a PM menu from a sized template. WinLoadMenu reads the template from a POSIX descriptor without changing the file offset. The parent owns the menu, and each submenu is an object window owned by its containing menu. FCF_MENU attaches the resource as a standard frame control. Local synchronous menu messages query, insert and edit items. MM_REMOVEITEM detaches the submenu and leaves its window alive. MM_DELETEITEM destroys the submenu. GPI draws menu labels, mnemonics and separators. The frame allows additional rows when the menu bar is narrow. Keyboard and pointer tracking use the menu's visual layout. The menu temporarily takes focus and pointer capture, then restores them on exit. The owner can veto a command through WM_MENUSELECT. For MIS_OWNERDRAW items, it supplies the size through WM_MEASUREITEM and draws within the item clip through WM_DRAWITEM. For MIS_BITMAP items, WinLoadMenu looks up the binary or decimal resource ID in the same NE module. GPI draws the loaded bitmap, and its dimensions are included in menu layout.

MUWNDPROC exposes the native WC_MENU procedure. MM_ISITEMVALID checks whether an item can be selected and can search submenus. A disabled heading blocks access to a closed submenu. An already tracked submenu remains accessible. The second message parameter is reserved in the 4.99 implementation.

For a local MIS_BITMAP item, pass the address of a live GPI Bitmap as the native handle in MM_INSERTITEM, MM_SETITEM or MM_SETITEMHANDLE. The menu copies the raster and palette during the synchronous call. The original bitmap can then be released. MM_SETITEM preserves the copy when the handle is unchanged. MM_SETITEMHANDLE refreshes the copy and clears the image when passed zero. Pointer-bearing menu messages are restricted to synchronous calls on the local thread.

The Rust PM dialog template reader validates OS/2 NE RT_DIALOG resources, including the tree of entries and the offsets to class names, text, and control data. It exposes items in template order and preserves text bytes in the original code page.

WinEnumDlgItem enumerates the immediate children of a dialog in Z-order. The starting HWND may belong to a nested window. The graphics service locks the selected HWND if necessary during the lookup operation.

WinQueryQueueInfo returns the PID, TID, and queue capacity. HMQ_CURRENT denotes the calling thread's queue. An incomplete request copies only the requested integer words of the structure.

WinOpenClipbrd acquires the shared clipboard of the graphical session on behalf of the thread. Waiting for a busy clipboard goes through POSIX poll and allows incoming synchronous PM messages. WinCloseClipbrd releases the acquisition, and WinEnumClipbrdFmts enumerates the formats from the shared storage independently of the clipboard acquisition.

WinQueryClipbrdFmtInfo reports the format attributes through the same buffer used by Win32 applications. The query is available without acquiring the buffer. If the format is absent, the output value is preserved. PM reports its corresponding format numbers and CFI_POINTER for text in the flat address space.

WinSetClipbrdData stores text and arbitrary data from a memory range, and accepts bitmaps and metafiles as GPI objects. After a successful transfer of the object, the original handle is freed unless the application specified CFI_OWNERFREE. A bitmap transfers the palette, physical dimensions, and image rows. WinQueryClipbrdData restores the object into the recipient's memory or returns the required size. Standard PM graphics formats use their own representations. Text and user data are stored in the shared buffer with Win32.

The 9P service publishes the data and flags simultaneously after the write is fully received. A deferred format triggers WM_RENDERFMT at the owner. PMWIN processes queue messages while waiting via POSIX poll.

WinSetClipbrdOwner assigns the owner independently of the clipboard acquisition. WinQueryClipbrdOwner may lock the returned HWND. WinEmptyClipbrd delivers WM_DESTROYCLIPBOARD to the owner and clears the data. When the owner window is destroyed, PMWIN sends it WM_RENDERALLFMTS and releases ownership.

WinSetClipbrdViewer assigns a single PM viewer and immediately delivers WM_DRAWCLIPBOARD to it. WinQueryClipbrdViewer may lock the HWND. WinCloseClipbrd delivers a notification after the buffer changes. When the window is destroyed, the registration is removed. Win32 applications keep their own viewer chain for the shared buffer.

WinCreateAtomTable and WinQuerySystemAtomTable open private and shared atom tables to applications via POSIX and 9P. Names are case-sensitive, and numeric atoms do not occupy entries. WinAddAtom and WinDeleteAtom change the reference count. Private tables are freed when the process terminates. The session reserves 32 tables, including the system table, and 256 names up to 255 bytes long. The size and bucket-count parameters are preserved in the signature.

WinGetCurrentTime returns milliseconds since system start via the POSIX monotonic clock. As in OS/2 4.99, the call does not depend on the passed HAB or on the presence of a queue.

WinStartTimer creates or updates a window timer. With a null HWND, the graphics service allocates a thread timer ID. WM_TIMER passes through queue filters, and missed intervals are coalesced into a single pending message. WinWaitMsg wakes on a new WM_TIMER. After a peek without removal, that instance no longer wakes WinWaitMsg. WinStopTimer deletes the timer along with the pending notification. For blocking reads, the DLL obtains the nearest suitable deadline via 9P and passes the remaining time to POSIX poll.

Running `make -C os pmwin-check` builds the DLL and the guest image. The [guest program](programs/src/bin/pmwin-probe.rs) loads `/native/PMWIN.DLL` from the archive via POSIX and 9P, matches addresses by names and ordinals, and verifies sending from another process. The [graphics server](user/src/ninep/pm_queue.rs) performs selection by filter and reports its readiness via POSIX poll. A single session holds up to 24 queues and reserves up to 256 entries. The microkernel provides isolation and IPC.

[RECTL operations](win-user/src/pmwin/rect.rs) include construction, copying, comparison, offsetting, inflation, intersection, union, and subtraction. The structure stores four LONGs. As in the original 4.99, WinCopyRect copies all bits, and geometric operations use the low signed words. The left and bottom edges are included in the rectangle. The top and right edges are excluded. WinMakeRect and WinMakePoints convert coordinates to signed words in place.
