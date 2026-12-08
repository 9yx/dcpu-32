English · [Русский](pm-desktop.ru.md) · [简体中文](pm-desktop.zh-Hans.md) · [日本語](pm-desktop.ja.md)

# Native PM desktop

Run `make -C os pm-desktop` with the [guest toolchain](../tools/rustc-dcpu32/README.md) and SDL3. The image boots into Desktop Tasks. Choose **Starter** to open the other applications. To build the image and archive without opening SDL, run `make -C os pm-desktop-image`. Run `make -C os pm-desktop-check` for the headless guest check.

Run `make -C os pm-desktop-gpu` to open the desktop in a single VirtIO GPU window. PM paints opaque controls into local buffers and publishes changed rectangles through Sysmem and 9P. The graphics service presents the monochrome composition on Hercules and transfers changed rectangles to the optional GPU in XRGB8888.

When VirtIO-GPU provides overlay positioning, the service can put the frontmost eligible opaque layer on a hardware plane. Moving an unchanged layer updates the plane position without uploading its pixels again. To install an OpenType desktop font, pass `PM_SYSTEM_FONT=/absolute/path/to/font.ttf` to either desktop target. [PM system font and locale](gdi.md)

The graphics server groups PM scanout updates for up to 1 ms before submitting them to VirtIO-GPU. It still presents hardware input and caret blink updates immediately.

| Program | Actions |
| --- | --- |
| `pmexec [program [arg ...]]` | Select a built-in utility or type a POSIX executable path and its arguments. Quotes group an argument and backslash escapes the following character. Plain program names use `PATH`. |
| `pmfile [directory]` | Browse directories, open a native executable, create folders, copy or move entries, and delete files or empty folders. Type the destination path for **Go to**, **New folder**, **Copy to**, or **Move to**. Press **Copy to**, **Move to**, or **Delete** twice to confirm. Existing copy and rename rules determine replacement. |
| `pmcpl` | Select a setting and edit its value, then choose **Apply**. The session shares the primary button, double-click interval and cursor blink settings. **Test bell** uses the guest speaker. |
| `pmshell` | List titled application windows. **Switch** activates the selected window and **End task** asks it to close. Use **Refresh** to update the list. |
| `pmspool [queue-directory]` | Enter an absolute path to an IBM_Q_STD metafile and choose **Submit file**. **Print** runs the queue worker. **Cancel job** removes a pending or failed job after confirmation. **Retry job** requeues a failed job. The default private queue is `/tmp/pm-print-UID`. |

Use Tab and Shift+Tab to move between controls and Enter on a list item to invoke the first action. To keep the queue across guest restarts, select a private directory on writable storage.

The [guest entry points](programs/src/bin/pmshell.rs) call the shared [application and POSIX adapter](programs/src/pm_apps/mod.rs). The [window adapter](programs/src/pm_apps/view.rs) binds PMWIN controls and uses PMGPI for painting. Both the graphics session and the filesystem use the [guest 9P namespace](9p.md). The [spool worker](programs/src/bin/gpi-spooler.rs) claims ready files and streams printer output to `/dev/lpt1`.
