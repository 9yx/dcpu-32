#![no_std]
#![no_main]
use core::arch::{asm, global_asm};
use dcpu32_user::console_requests as request;

// Only used by the server and USB monitor. Never inline key bytes into EL0 text.
#[link_section = ".service_key"]
static SERVICE_KEY: [u8; 32] = *include_bytes!(concat!(env!("ARM64_PAIR"), "/monitor.key"));

fn service_key() -> &'static [u8; 32] {
    core::hint::black_box(&SERVICE_KEY)
}

#[macro_use]
mod board;
#[path = "terminal/browser.rs"]
mod browser;
#[path = "../../arch/arm64/tb128fu/controls.rs"]
mod controls;
#[path = "terminal/debug.rs"]
mod debug;
#[path = "../../arch/arm64/tb128fu/display.rs"]
mod display;
#[path = "../../arch/arm64/tb128fu/dwc3.rs"]
mod dwc3;
#[path = "apps/executable.rs"]
mod executable;
#[path = "storage/files.rs"]
mod files;
#[path = "../../arch/arm64/tb128fu/himax.rs"]
mod himax;
#[path = "terminal/input.rs"]
mod input;
#[path = "apps/loader.rs"]
mod loader;
mod posix;
#[path = "terminal/panel.rs"]
mod panel;
#[path = "../../arch/arm64/tb128fu/pm6125.rs"]
mod pm6125;
#[path = "terminal/touch.rs"]
mod touch;
#[path = "storage/ufs.rs"]
mod ufs;
#[path = "storage/volume.rs"]
mod volume;
use controls::clock;
use debug::Action;
#[cfg(not(scripted_keys))]
use pm6125::Pmic;
use pm6125::{frequency, ticks};
#[cfg(scripted_keys)]
#[path = "terminal/scripted.rs"]
mod scripted;
#[cfg(scripted_keys)]
use scripted::Pmic;

global_asm!(
    ".section .entry,\"ax\"",
    ".global user_entry",
    "user_entry:",
    "b console_main",
    "b posix_main",
    "b monitor_main",
    "b exec_main",
    "b handoff_report"
);
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    unsafe { asm!("svc #2", options(noreturn)) }
}

fn write(text: &[u8]) {
    assert_eq!(dcpu32_user::write(1, text), Ok(text.len()));
}

#[no_mangle]
extern "C" fn console_main() -> ! {
    let commands: [&[u8]; 7] = [
        b"uname ", b"uptime", b"gpi   ", b"files ", b"data  ", b"help  ", b"usb   ",
    ];
    let mut env = dcpu32_programs::tablet::Environment::default();
    let mut last_status = 0;
    let mut slot_stats = None;
    let mut selected = 0;
    let mut graphical = false;
    let mut browser: Option<browser::Browser> = None;
    let start = ticks();
    request::no_echo().unwrap();
    write(b"POSIX / 9P2000.L\n\n\n\nVOL +/-  select\nPOWER    run\n\n");
    let mut apps = loader::Loader::new();
    #[cfg(scripted_keys)]
    unsafe {
        assert!(fp_test());
        assert_eq!(event_test(), Ok(()));
        {
            use dcpu32_user::{self as os, termios::{ICANON, TCSANOW, VMIN, VTIME}};
            let original = os::tcgetattr(0).unwrap();
            let mut timed = original;
            timed.c_lflag &= !ICANON;
            timed.c_cc[VMIN] = 0;
            timed.c_cc[VTIME] = 1;
            os::tcsetattr(0, TCSANOW, &timed).unwrap();
            let start = os::time::monotonic_micros().unwrap();
            assert_eq!(os::read(0, &mut [0; 1]), Ok(0));
            assert!(os::time::monotonic_micros().unwrap() >= start + 100_000);
            os::tcsetattr(0, TCSANOW, &original).unwrap();
        }
        use dcpu32_user::poll::{poll, PollFd, POLLIN, POLLHUP};
        let (reader, writer) = dcpu32_user::pipe().unwrap();
        let mut fds = [PollFd::new(reader, POLLIN), PollFd::new(-1, POLLIN)];
        assert_eq!(poll(&mut fds, 0), Ok(0));
        let before = dcpu32_user::time::monotonic_micros().unwrap();
        assert_eq!(poll(&mut fds, 10), Ok(0));
        assert!(dcpu32_user::time::monotonic_micros().unwrap() >= before + 10_000);
        assert_eq!(dcpu32_user::write(writer, b"x"), Ok(1));
        assert_eq!(poll(&mut fds, -1), Ok(1));
        assert_eq!((fds[0].revents, fds[1].revents), (POLLIN, 0));
        dcpu32_user::close(writer).unwrap();
        assert_eq!(poll(&mut fds, 0), Ok(1));
        assert_eq!(fds[0].revents, POLLIN | POLLHUP);
        dcpu32_user::close(reader).unwrap();
        assert_eq!(board_call!(CoreStates), [u32::MAX; 8]);
        assert_eq!(board_call!(BootIrq), [u32::MAX; 8]);
        assert_eq!(board_call!(BootTimer), [u32::MAX; 8]);
        assert_eq!(board_call!(BootPpi), [u32::MAX; 8]);
        assert_eq!(board_call!(BootBorrow), [u32::MAX; 8]);
        assert_eq!(board_call!(BootOnce), [u32::MAX; 8]);
        assert_eq!(board_call!(BootWindow), [u32::MAX; 8]);
        assert_eq!(board_call!(BootRoute), [u32::MAX; 8]);
        assert_eq!(board_call!(CoreTest), [u32::MAX; 8]);
        assert_eq!(board_call!(ChargerDiagnostic), [u32::MAX; 8]);
        assert_eq!(board_call!(HealthDiagnostic), [u32::MAX; 8]);
        assert_eq!(board_call!(BusDiagnostic), [u32::MAX; 8]);
        assert_eq!(&board_call!(BatteryPins)[..4], &[u32::MAX; 4]);
        assert_eq!(&board_call!(Battery)[..4], &[u32::MAX; 4]);
        assert_eq!(&board_call!(Health)[..3], &[i32::MIN as u32, 0, 0]);
        let fd = dcpu32_user::open_mode(
            b"/tmp/block",
            dcpu32_user::O_RDWR | dcpu32_user::O_CREAT,
            0o600,
        )
        .unwrap();
        assert_eq!(request::write_block(fd, &[0x55; 4096]), Ok(4096));
        assert_eq!(dcpu32_user::lstat(b"/tmp/block").unwrap().st_size, 4096);
        assert_eq!(dcpu32_user::pwrite(fd, b"abc", 13), Ok(3));
        let mut sample = [0; 3];
        assert_eq!(dcpu32_user::pread(fd, &mut sample, 13), Ok(3));
        assert_eq!(&sample, b"abc");
        assert_eq!(dcpu32_user::pwrite(fd, &[0x55; 3], 13), Ok(3));
        dcpu32_user::close(fd).unwrap();
        let fd = dcpu32_user::open(b"/tmp/block", dcpu32_user::O_RDONLY).unwrap();
        let mut block = [0; 4096];
        assert_eq!(request::read_block(fd, &mut block), Ok(4096));
        assert!(block.iter().all(|&b| b == 0x55));
        dcpu32_user::close(fd).unwrap();
        dcpu32_user::unlink(b"/tmp/block").unwrap();
        assert_eq!(
            request::proof(&[0x55; 32], &[0x33; 16]),
            [125, 238, 243, 105, 166, 6, 180, 74, 243, 82, 67, 180, 118, 114, 224, 233]
        );
        // A 2 MiB request exceeds the boot pool. Recover without losing the
        // POSIX session before exercising the real panel mapping.
        use dcpu32_user::sysmem::{Constraints, XRGB8888};
        assert_eq!(
            request::panel_buffer(Constraints::exact(XRGB8888, 1024, 512, 1)),
            Err(dcpu32_user::ENOMEM)
        );
        files::execute(b"put test abcdefghijk", |_| {}).unwrap();
        files::execute(b"ls", |name| assert_eq!(name, b"test")).unwrap();
        let mut data = [0; 11];
        let mut n = 0;
        files::execute(b"cat /tmp/test", |chunk| {
            data[n..n + chunk.len()].copy_from_slice(chunk);
            n += chunk.len();
        })
        .unwrap();
        assert_eq!(&data, b"abcdefghijk");
        let mut russian = env.clone();
        russian.set(b"LANG=ru_RU.UTF-8").unwrap();
        assert!(russian.set(b"LANG=invalid").is_err());
        assert_eq!(apps.run(b"grep -q abc /tmp/test", &russian), Some(0));
        apps.install_probe();
        let mut run = |line: &[u8]| apps.run(line, &env);
        assert_eq!(dcpu32_user::stat(b"/tmp/test").unwrap().st_size, 11);
        assert_eq!(
            dcpu32_user::realpath(b"/tmp/test", &mut [0; 20]).unwrap(),
            b"/tmp/test"
        );
        assert_eq!(run(b"grep -q abc < /tmp/test"), Some(0));
        assert_eq!(run(b"grep -q abc < /tmp/missing"), Some(126));
        assert_eq!(run(b"pmcpl set double-click 379"), Some(0));
        assert_eq!(run(b"pmcpl get double-click"), Some(0));
        assert_eq!(run(b"pmcpl set double-click 500"), Some(0));
        assert_eq!(run(b"dltest"), Some(0));
        #[cfg(scripted_preempt)]
        {
            assert_eq!(run(b"proctest preempt"), Some(0));
            assert_eq!(run(b"proctest workers"), Some(0));
            let before = board_call!(WorkerPower);
            let runtime = board_call!(WorkerRuntime);
            let yields = board_call!(WorkerYields);
            let steals = board_call!(WorkerSteals);
            let repeats = board_call!(RepeatSteals);
            let detached = board_call!(DetachedFrames);
            let backlog = board_call!(BacklogSteals);
            assert_eq!(run(b"proctest queues"), Some(0));
            let starts = board_call!(WorkerStarts);
            assert_eq!(starts[0] != 0, before[4] != 0);
            assert!((starts[2]..=2 * starts[2]).contains(&starts[1]));
            assert!(starts[3] <= starts[4]);
            assert!(starts[5] <= starts[3] && starts[6] <= starts[3]);
            assert_eq!(starts[4] != 0, before[4] != 0);
            let migrated = board_call!(WorkerSteals);
            let drained = board_call!(RepeatSteals);
            let released = board_call!(DetachedFrames);
            assert_eq!(released[0], detached[0]);
            assert_eq!(released != detached, before[4] != 0);
            let extra = board_call!(BacklogSteals);
            for i in 0..8 {
                assert!(extra[i].wrapping_sub(backlog[i]) <= migrated[i].wrapping_sub(steals[i]));
                let moves = migrated[i].wrapping_sub(steals[i]);
                assert!(drained[i].wrapping_sub(repeats[i]) <= moves.saturating_sub(1));
            }
            assert_eq!(migrated != steals, before[4] != 0);
            if before[4] == 0 { assert_eq!(board_call!(WorkerYields), yields); }
            let after = board_call!(WorkerPower);
            let queued = after[5].wrapping_sub(before[5]);
            let local = after[7].wrapping_sub(before[7]);
            assert!(local <= queued && extra[0].wrapping_sub(backlog[0]) <= queued - local);
            let elapsed = board_call!(WorkerRuntime);
            for i in 0..8 {
                let active = if i == 0 { before[4] != 0 } else { before[4] & (1 << i) != 0 };
                assert_eq!(elapsed[i] != runtime[i], active);
            }
            assert_eq!(after[5] != before[5], before[4] != 0);
            assert_eq!(after[6] != before[6], before[4] != 0);
            assert_eq!(after[7] != before[7], before[4] != 0);
            let initial = board_call!(FullStats);
            assert_eq!(run(b"proctest denials"), Some(0));
            assert_eq!(run(b"proctest queries"), Some(0));
            let final_stats = board_call!(FullStats);
            for i in [3, 4, 5, 6] {
                assert_eq!(final_stats[i] != initial[i], before[4] != 0);
            }
            assert_eq!(run(b"proctest clocks"), Some(0));
            let clocks = board_call!(FullStats);
            for i in [5, 6] {
                assert_eq!(clocks[i] != final_stats[i], before[4] != 0);
            }
            for command in [b"proctest calls".as_slice(), b"proctest duo"] {
                let initial = board_call!(WorkerStarts);
                assert_eq!(run(command), Some(0));
                let final_counts = board_call!(WorkerStarts);
                let delivered = final_counts[7].wrapping_sub(initial[7]);
                assert_eq!(delivered != 0, before[4] != 0);
                // Duo can only start independently on a remote subset.
                assert_eq!(final_counts[0] != initial[0], before[4] != 0);
                assert_eq!(final_counts[1], 2 * starts[2]);
            }
            // Keep the queue populated across repeated yields. In short
            // groups an active worker can take the last offer before CPU 0.
            if before[4] != 0 {
                for _ in 0..3 {
                    assert_eq!(run(b"proctest refill"), Some(0));
                    if board_call!(WorkerSteals)[0] != steals[0] { break; }
                }
            }
            assert_eq!(board_call!(WorkerSteals)[0] != steals[0], before[4] != 0);
        }
        assert_eq!(run(b"proctest timer"), Some(0));
        assert_eq!(run(b"proctest cputimer"), Some(0));
        assert_eq!(run(b"proctest faults"), Some(0));
        assert_eq!(run(b"proctest orphan"), Some(0));
        assert_eq!(run(b"true"), Some(0));
        assert_eq!(run(b"proctest slots"), Some(0));
        assert_eq!(run(b"proctest ready"), Some(0));
        assert_eq!(run(b"proctest"), Some(0));
        assert_eq!(run(b"env -i K=v /tmp/execprobe ok"), Some(35));
        assert_eq!(run(b"xargs /tmp/execprobe < /tmp/test"), Some(0));
        dcpu32_user::unlink(b"/tmp/execprobe").unwrap();
        assert_eq!(run(b"cksum /tmp/test"), Some(0));
        assert_eq!(run(b"libcrc.so"), None);
        assert_eq!(run(b"mkdir /tmp/sub"), Some(0));
        assert_eq!(run(b"rmdir /tmp/sub"), Some(0));
        assert_eq!(run(b"sync"), Some(0));
        assert_eq!(run(b"true"), Some(0));
        assert_eq!(run(b"false"), Some(1));
        assert_eq!(run(b"cmp /tmp/test /tmp/test"), Some(0));
        files::execute(b"put t abcdefghijk", |_| {}).unwrap();
        assert_eq!(run(b"cmp /tmp/test /tmp/t"), Some(0));
        assert_eq!(run(b"unlink /tmp/t"), Some(0));
        files::execute(b"rm test", |_| {}).unwrap();
        assert_eq!(
            files::execute(b"cat test", |_| {}),
            Err(dcpu32_user::ENOENT)
        );
        asm!("brk #0", "nop");
    }
    loop {
        write(b"\r> ");
        write(if browser.is_some() {
            b"files "
        } else {
            commands[selected]
        });
        let mut line = [0; debug::LINE_BYTES];
        let mut used = 0;
        loop {
            let limit = if used == 0 { 8 } else { 7 };
            let end = line.len().min(used + limit);
            let n = dcpu32_user::read(0, &mut line[used..end]).unwrap();
            assert!(n != 0);
            used += n;
            if line[used - 1] == b'\n' {
                break;
            }
        }
        let command = match &line[..used - 1] {
            [prefix @ (b'T' | b'S' | b'I' | b'M' | b'F' | b'D' | b'G' | b'C' | b'P' | b'R' | b'L' | b'V' | b'H' | b'X' | b'Y' | b'K' | b'J' | b'B' | b'U' | b'N'), status @ ..] => {
                write(match *prefix {
                    b'N' => b"\r> gpubank\n",
                    b'U' => b"\r> gpusmmu\n",
                    b'K' => b"\r> gpuclk\n",
                    b'J' => b"\r> gputree\n",
                    b'B' => b"\r> gpuread\n",
                    b'X' => b"\r> gpucx \n",
                    b'Y' => b"\r> gpugx \n",
                    b'H' => b"\r> rpmhdr\n",
                    b'L' => b"\r> gpulink\n",
                    b'V' => b"\r> gpuvote\n",
                    b'R' => b"\r> gpurpm\n",
                    b'P' => b"\r> gpuset\n",
                    b'C' => b"\r> gpucc \n",
                    b'G' => b"\r> gpu   \n",
                    b'T' => b"\r> touch \n",
                    b'S' => b"\r> tstat \n",
                    b'I' => b"\r> tinfo \n",
                    b'M' => b"\r> tmode \n",
                    b'F' => b"\r> tfwst \n",
                    _ => b"\r> tdiag \n",
                });
                write(status);
                write(b"\n");
                continue;
            }
            [b't', a, b, c, d] => {
                let x = usize::from(a - 32) * 64 + usize::from(b - 32);
                let y = usize::from(c - 32) * 64 + usize::from(d - 32);
                if let Some(view) = browser.as_mut() {
                    if panel::tap(view, x, y) {
                        if !panel::refresh(Some(view)) {
                            browser = None;
                            write(b"\nGPI error\n");
                        }
                        continue;
                    }
                    b"usb".as_slice()
                } else {
                    b"files".as_slice()
                }
            }
            b"b" => {
                unsafe {
                    asm!("brk #0", "nop");
                }
                continue;
            }
            [key @ (b'u' | b'd' | b'p')] if browser.is_some() => {
                let b = browser.as_mut().unwrap();
                if b.press(*key) {
                    if !panel::refresh(Some(b)) {
                        write(b"\nGPI error\n");
                        browser = None;
                    }
                    continue;
                }
                b"usb".as_slice()
            }
            b"u" => {
                selected = (selected + commands.len() - 1) % commands.len();
                continue;
            }
            b"d" => {
                selected = (selected + 1) % commands.len();
                continue;
            }
            b"p" => commands[selected].trim_ascii_end(),
            [b':', text @ ..] => {
                write(b"\r> ");
                write(text);
                if text.len() < 6 {
                    write(&b"      "[text.len()..]);
                }
                text
            }
            _ => panic!(),
        };
        write(b"\n");
        match command {
            #[cfg(worker_probe)]
            b"smpirq" => {
                if board_call!(WorkerProbe)[0] != 1 {
                    last_status = 1;
                    write(b"Worker probe unavailable");
                } else {
                    let result = apps.run(b"proctest preempt", &env);
                    let mut words = board_call!(ProcessResult);
                    words[5] = result.unwrap_or(-1) as u32;
                    let mut out = [0; debug::LINE_BYTES];
                    let len = debug::hex_reply(&mut out,
                        b"I1=00000000 I2=00000000\nN=00000000 O=00000000\nR=00000000 E=00000000", words);
                    write(&out[..len]);
                    last_status = u64::from(words[0] == 0 || words[1] == 0 || words[3] == 0
                        || words[4] != 0 || result != Some(0));
                }
            }
            b"smpfull" => {
                let mut out = [0; debug::LINE_BYTES];
                let len = debug::hex_reply(&mut out, b"ALL=00000000 I0=00000000", board_call!(FullStats));
                write(&out[..len]);
            }
            b"smpdeny" | b"smpquery" => {
                let mut out = [0; debug::LINE_BYTES];
                let mut words = board_call!(FullStats);
                let format = if command == b"smpdeny" {
                    words.copy_within(3..5, 0);
                    b"DENY=00000000 IRQ=00000000"
                } else {
                    words.copy_within(5..7, 0);
                    b"READ=00000000 IRQ=00000000"
                };
                let len = debug::hex_reply(&mut out, format, words);
                write(&out[..len]);
            }
            b"smpsolo" => {
                let mut out = [0; debug::LINE_BYTES];
                let mut words = board_call!(FullStats);
                words[0] = words[2];
                let len = debug::hex_reply(&mut out, b"LOCAL=00000000", words);
                write(&out[..len]);
            }
            b"smpbudget" => {
                let mut out = [0; debug::LINE_BYTES];
                let mut words = board_call!(WorkerPower);
                words.copy_within(5..7, 0);
                let len = debug::hex_reply(&mut out, b"RUN=00000000 CAP=00000000", words);
                write(&out[..len]);
            }
            b"smppipe" => {
                let mut out = [0; debug::LINE_BYTES];
                let len = debug::hex_reply(&mut out, b"RUN=00000000 HELD=00000000 IRQ=00000000", board_call!(PendingDispatch));
                write(&out[..len]);
            }
            b"smpstart" => {
                let mut out = [0; debug::LINE_BYTES];
                let len = debug::hex_reply(&mut out, b"FAST=00000000 SKIP=00000000", board_call!(WorkerStarts));
                write(&out[..len]);
            }
            b"smpcall" => {
                let mut out = [0; debug::LINE_BYTES];
                let mut words = board_call!(WorkerStarts);
                words[0] = words[7];
                let len = debug::hex_reply(&mut out, b"CALL=00000000", words);
                write(&out[..len]);
            }
            b"smpearly" => {
                let mut out = [0; debug::LINE_BYTES];
                let mut words = board_call!(WorkerStarts);
                words.copy_within(5..7, 0);
                let len = debug::hex_reply(&mut out, b"MOVE=00000000 QUEUE=00000000", words);
                write(&out[..len]);
            }
            b"smpfinish" => {
                let mut out = [0; debug::LINE_BYTES];
                let mut words = board_call!(WorkerStarts);
                words.copy_within(3..5, 0);
                let len = debug::hex_reply(&mut out, b"EARLY=00000000 ALL=00000000", words);
                write(&out[..len]);
            }
            b"smplocal" => {
                let mut out = [0; debug::LINE_BYTES];
                let mut words = board_call!(WorkerPower);
                words[0] = words[7];
                words[1] = words[5];
                let len = debug::hex_reply(&mut out, b"CPU0=00000000 RUN=00000000", words);
                write(&out[..len]);
            }
            b"smpqueue" => {
                let mut out = [0; debug::LINE_BYTES];
                let mut words = board_call!(WorkerPower);
                words.copy_within(4..6, 0);
                let len = debug::hex_reply(&mut out, b"MASK=00000000 RUN=00000000", words);
                write(&out[..len]);
            }
            b"smpipi" => {
                let mut out = [0; debug::LINE_BYTES];
                let mut words = board_call!(WorkerPower);
                words.copy_within(2..4, 0);
                let len = debug::hex_reply(&mut out, b"TX=00000000 RX=00000000", words);
                write(&out[..len]);
            }
            b"smppower" => {
                let mut out = [0; debug::LINE_BYTES];
                let len = debug::hex_reply(&mut out, b"ON=00000000 OFF=00000000", board_call!(WorkerPower));
                write(&out[..len]);
            }
            b"smptime" | b"smpyield" | b"smpsteal" | b"smpextra" | b"smprepeat" | b"smpdetach"
            | b"smpredis" | b"smprejob" => {
                let mut out = [0; debug::LINE_BYTES];
                let words = match command {
                    b"smptime" => board_call!(WorkerRuntime),
                    b"smpyield" => board_call!(WorkerYields),
                    b"smpextra" => board_call!(BacklogSteals),
                    b"smprepeat" => board_call!(RepeatSteals),
                    b"smpdetach" => board_call!(DetachedFrames),
                    b"smpredis" => board_call!(Redispatched),
                    b"smprejob" => board_call!(RedispatchedJobs),
                    _ => board_call!(WorkerSteals),
                };
                let len = debug::hex_reply(&mut out,
                    b"0=00000000 1=00000000\n2=00000000 3=00000000\n4=00000000 5=00000000\n6=00000000 7=00000000",
                    words);
                write(&out[..len]);
            }
            b"smpload" => {
                let mut out = [0; debug::LINE_BYTES];
                let mut words = board_call!(FullStats);
                words[0] = words[7];
                let len = debug::hex_reply(&mut out, b"MOVED=00000000", words);
                write(&out[..len]);
            }
            b"smpstat" => {
                let mut out = [0; debug::LINE_BYTES];
                let len = debug::hex_reply(&mut out,
                    b"O=00000000 1=00000000\n2=00000000 3=00000000\n4=00000000 5=00000000\n6=00000000 7=00000000",
                    board_call!(WorkerStats));
                write(&out[..len]);
            }
            b"slotstat" => {
                if let Some(stats) = slot_stats {
                    let mut out = [0; debug::LINE_BYTES];
                    let len = debug::hex_reply(&mut out, b"WIDTH=00000000 PEAK=00000000", stats);
                    write(&out[..len]);
                    last_status = 0;
                } else {
                    write(b"Run slotrun first");
                    last_status = 1;
                }
            }
            b"cpuprobe" | b"childtest" | b"apptest" | b"migrtest" | b"pairtest" | b"forkrun" | b"slotrun" => {
                let armed = match command {
                    b"childtest" => board_call!(ArmChildTest),
                    b"slotrun" => { slot_stats = None; board_call!(ArmSlotRun) }
                    b"forkrun" => board_call!(ArmForkRun),
                    b"pairtest" => board_call!(ArmPairTest),
                    b"migrtest" => board_call!(ArmMigration),
                    b"apptest" => board_call!(ArmAppTest),
                    _ => board_call!(ArmProcess),
                };
                if armed[0] == 0 {
                    last_status = 1;
                    write(b"CPU unavailable");
                } else {
                    let program: &[u8] = if command == b"slotrun" { b"proctest ready" } else { b"proctest" };
                    let result = apps.run(program, &env);
                    let words = board_call!(ProcessResult);
                    let mut out = [0; debug::LINE_BYTES];
                    let (template, ok) = if command == b"slotrun" {
                        (b"M=00000000 N=00000000\nX=00000000 S=00000000\nRC=00000000 D=00000000".as_slice(),
                         words[0].count_ones() == 9 && words[1] > 1 && words[2] > 0 && words[3] > 0
                         && words[4] == 0 && words[5] > words[1] * 2 && words[5] <= words[1] * 7)
                    } else if command == b"forkrun" {
                        (b"P=00000000 C=00000000\nDT=00000000 T=00000000\nRC=00000000 D=00000000".as_slice(),
                         words[2] > 0 && words[3] as usize == loader::tls_address()
                         && words[4] == 0 && words[5] == 3)
                    } else if command == b"pairtest" {
                        (b"PARENT=00000000\nCHILD=00000000\nRC=00000000".as_slice(),
                         words[0] >= 2 && words[1] >= 2 && words[0] != words[1] && words[2] == 0)
                    } else if command == b"migrtest" {
                        (b"M=00000000 N=00000000\nPC=00000000 E=00000000\nTP=00000000 R=00000000".as_slice(),
                         words[0] == 0xfe && words[1] == 7 && words[3] == 0x56000000
                         && words[4] as usize == loader::tls_address() && words[5] == 0)
                    } else if command == b"apptest" {
                        (b"CPU=00000000\nPC=00000000\nESR=00000000\nSP=00000000\nTP=00000000\nRC=00000000".as_slice(),
                         (4..8).contains(&words[0]) && (executable::ENTRY + 4..=0x42200000).contains(&(words[1] as usize))
                         && words[1] & 3 == 0 && words[2] == 0x56000000 && words[5] == 0
                         && words[4] as usize == loader::tls_address())
                    } else if command == b"childtest" {
                        (b"MASK=00000000\nSLOT=00000000\nRC=00000000".as_slice(),
                         words[0] == 0xfe && words[1] >= 2 && words[2] == 0)
                    } else {
                        (b"CPU=00000000\nPC=00000000\nESR=00000000".as_slice(),
                         words[0] != 0 && words[2] == 0x56000000)
                    };
                    let len = debug::hex_reply(&mut out, template, words);
                    write(&out[..len]);
                    last_status = u64::from(result != Some(0) || !ok);
                    if command == b"slotrun" && last_status == 0 {
                        slot_stats = Some([words[6], words[7]]);
                    }
                }
            }
            b"fptest" => {
                let ok = fp_test();
                last_status = u64::from(!ok);
                write(if ok { b"FP SIMD IPC OK" } else { b"FP SIMD IPC FAIL" });
            }
            b"eventtest" => {
                match event_test() {
                    Ok(()) => {
                        write(b"eventfd timerfd epoll OK");
                        last_status = 0;
                    }
                    Err(error) => {
                        let mut out = [0; debug::LINE_BYTES];
                        let len = debug::hex_reply(&mut out, b"ERR=00000000", [error]);
                        write(&out[..len]);
                        last_status = 1;
                    }
                }
            }
            b"smptest" => {
                let mut out = [0; debug::LINE_BYTES];
                let len = debug::hex_reply(&mut out, b"CPU=00000000\nSUM=00000000\nRC=00000000", board_call!(SmpTest));
                write(&out[..len]);
            }
            b"bootonce" | b"bootwindow" | b"bootroute" | b"bootborrow" | b"bootppi" | b"bootirq" | b"boottimer" | b"irqel0" | b"irqonce" | b"timertest" | b"irqinfo" | b"cores" | b"coretest" | b"mmutest" | b"el0test" | b"chgdiag" => {
                let mut out = [0; debug::LINE_BYTES];
                let len = match command {
                    b"irqel0" => debug::hex_reply(&mut out,
                        b"R=00000000 P=00000000\nC=00000000 I=00000000\nD=00000000 N=00000000\nT=00000000 A=00000000",
                        board_call!(UserIrqOnce)),
                    b"bootonce" | b"irqonce" => debug::hex_reply(&mut out,
                        b"R=00000000 B=00000000\nC=00000000 I=00000000\nD=00000000 E=00000000\nT=00000000 A=00000000",
                        if command == b"bootonce" { board_call!(BootOnce) } else { board_call!(IrqOnce) }),
                    b"timertest" | b"boottimer" | b"bootborrow" => debug::hex_reply(&mut out,
                        b"R=00000000 N=00000000\nD=00000000 T=00000000\nP=00000000 Y=00000000\nE=00000000 A=00000000",
                        match command {
                            b"bootborrow" => board_call!(BootBorrow),
                            b"boottimer" => board_call!(BootTimer),
                            _ => board_call!(TimerTest),
                        }),
                    b"bootwindow" | b"bootroute" => debug::hex_reply(&mut out,
                        b"B=00000000 D=00000000\nS=00000000 I=00000000\nC=00000000 P=00000000\nG=00000000 V=00000000",
                        if command == b"bootwindow" { board_call!(BootWindow) } else { board_call!(BootRoute) }),
                    b"bootppi" => debug::hex_reply(&mut out,
                        b"P=00000000 E=00000000\nN=00000000 A=00000000\nC=00000000 G=00000000\nR=00000000 T=00000000",
                        board_call!(BootPpi)),
                    b"irqinfo" | b"bootirq" => debug::hex_reply(&mut out,
                        b"P=00000000 F=00000000\nD=00000000 A=00000000\nW=00000000 E=00000000\nT=00000000 G=00000000",
                        if command == b"bootirq" { board_call!(BootIrq) } else { board_call!(IrqInfo) }),
                    b"chgdiag" => debug::charger_reply(&mut out, board_call!(ChargerDiagnostic)),
                    b"mmutest" => debug::core_reply(&mut out, board_call!(MmuTest)),
                    b"el0test" => debug::core_reply(&mut out, board_call!(El0Test)),
                    b"cores" => debug::core_reply(&mut out, board_call!(CoreStates)),
                    _ => debug::core_reply(&mut out, board_call!(CoreTest)),
                };
                write(&out[..len]);
            }
            b"busdiag" | b"powerdiag" => {
                let (template, words) = if command == b"busdiag" {
                    (b"FW=00000000 CK=00000000 ST=00000000 IO=00000000\nFW=00000000 CK=00000000 ST=00000000 IO=00000000".as_slice(), board_call!(BusDiagnostic))
                } else {
                    (b"TC=00000000 RD=00000000\nE=00000000 I=00000000 L=00000000\nE=00000000 I=00000000 L=00000000".as_slice(), board_call!(HealthDiagnostic))
                };
                let mut out = [0; debug::LINE_BYTES];
                let len = debug::hex_reply(&mut out, template, words);
                write(&out[..len]);
            }
            b"battery" | b"battfifo" => {
                let [soc, mv, ma, phase, ..] = if command == b"battfifo" {
                    board_call!(Battery)
                } else {
                    board_call!(BatteryPins)
                };
                let mut out = [0; 72];
                let len = debug::battery_reply(&mut out, soc, mv, ma as i32, phase);
                write(&out[..len]);
            }
            b"health" => {
                let [temp, little, big, mode_a, mode_b, ..] = board_call!(Health);
                let mut out = [0; 72];
                let len = debug::health_reply(&mut out, temp as i32, [little, big], [mode_a, mode_b]);
                write(&out[..len]);
            }
            b"sysmem" => write(panel::status()),
            b"uname" => write(b"DCPU-32 aarch64"),
            b"uptime" => write(&clock((ticks() - start) / frequency())),
            b"help" => {
                write(b"uname uptime help usb");
                write(b"\necho TEXT ls cat rm\nput NAME TEXT gpi files");
            }
            b"usb" => {
                browser = None;
                graphical = false;
                write(b"\x12USB status above");
            }
            b"gpi" | b"files" | b"data" | b"files /data" => {
                #[cfg(scripted_keys)]
                if graphical && command == b"gpi" {
                    for i in 0..16 {
                        let mut cmd = *b"put report-00.txt ok";
                        cmd[11] += i / 10;
                        cmd[12] += i % 10;
                        files::execute(&cmd, |_| {}).unwrap();
                    }
                }
                let persistent = matches!(command, b"data" | b"files /data");
                browser = (command != b"gpi").then_some(browser::Browser {
                    persistent,
                    ..Default::default()
                });
                graphical = panel::refresh(browser.as_mut());
                #[cfg(scripted_keys)]
                assert!(graphical);
                if graphical {
                    write(if persistent {
                        b"Files /data"
                    } else if browser.is_some() {
                        b"Files /tmp"
                    } else {
                        b"GPI /tmp"
                    });
                } else {
                    browser = None;
                    write(b"GPI error");
                }
            }
            b"ufs" => ufs::report(),
            b"ufspt" => ufs::probe(),
            #[cfg(provision)]
            b"format userdata" => ufs::provision(),
            line if line.starts_with(b"LANG=")
                || line.starts_with(b"LC_")
                || line.starts_with(b"LOCPATH=") =>
            {
                last_status = u64::from(env.set(line).is_err());
                write(if last_status == 0 {
                    b"OK"
                } else {
                    b"invalid locale"
                });
            }
            b"gpuzap" => {
                match apps.gpu_zap() {
                    Ok(words) => {
                        last_status = u64::from(words[0] != 1);
                        let mut out = [0; debug::LINE_BYTES];
                        let n = debug::hex_reply(&mut out, b"ZAP=00000000 SCM=00000000 PAS=00000000", words);
                        write(&out[..n]);
                    }
                    Err(_) => {
                        last_status = 1;
                        write(b"GPU firmware unavailable");
                    }
                }
            }
            b"gpuroute" | b"gpustart" | b"gpucp" | b"gpufault" | b"gpuwrite" | b"gpufill" => {
                let [rc, ctrl, rp, wp, st, irq, cp, fault] = match command {
                    b"gpuroute" => board_call!(Route),
                    b"gpustart" => board_call!(Start),
                    b"gpufault" => board_call!(Fault),
                    b"gpuwrite" => board_call!(Write),
                    b"gpufill" => board_call!(Fill),
                    _ => board_call!(Snapshot),
                };
                last_status = u64::from(rc != 1);
                let mut out = [0; debug::LINE_BYTES];
                let template: &[u8] = if command == b"gpufault" {
                    b"RC=00000000 FS=00000000 LO=00000000 HI=00000000 A=00000000 B=00000000 ID=00000000 G=00000000"
                } else if matches!(command, b"gpuwrite" | b"gpufill") {
                    b"RC=00000000 DATA=00000000 R=00000000 W=00000000 S=00000000 I=00000000 P=00000000 F=00000000"
                } else {
                    b"RC=00000000 C=00000000 R=00000000 W=00000000 S=00000000 I=00000000 P=00000000 F=00000000"
                };
                let len = debug::hex_reply(&mut out, template, [rc, ctrl, rp, wp, st, irq, cp, fault]);
                write(&out[..len]);
            }
            b"gpubind" => {
                let rc = board_call!(Bind)[0];
                last_status = u64::from(rc != 1);
                match rc {
                    1 => write(b"CB0 enabled streams disconnected"),
                    0 => write(b"GPU tables required"),
                    _ => {
                        write(b"CB0 refused ");
                        write(&[b'0' + (rc / 10) as u8, b'0' + (rc % 10) as u8]);
                    }
                }
            }
            b"gpumap" => {
                let result = apps.gpu_stage();
                last_status = u64::from(result != Ok(true));
                write(match result {
                    Ok(true) => b"GPU tables staged 10 pages offline",
                    Ok(false) => b"GPU context unavailable",
                    Err(_) => b"GPU firmware unavailable",
                });
            }
            b"install-app" => {
                let blocks = unsafe { (*(&raw mut SCREEN)).as_mut().unwrap().debug.take_upload() };
                match apps.install(blocks) {
                    Ok(()) => write(b"OK"),
                    Err(error) => {
                        write(b"install error ");
                        write(dcpu32_programs::io::number(error as u64, &mut [0; 20]));
                    }
                }
            }
            [b'a', b'p', b'p', b'-', b'i', b'd', b' ', name @ ..] => write(
                dcpu32_programs::io::number(apps.version(name), &mut [0; 20]),
            ),
            b"apps" => apps.list(),
            b"status" => {
                let mut digits = [0; 20];
                write(dcpu32_programs::io::number(last_status, &mut digits));
            }
            _ => {
                if let Some(status) = apps.run(command, &env) {
                    last_status = u64::from(status as u8);
                    if command.starts_with(b"echo") && !command.windows(2).any(|w| w == b"\\c") {
                        continue;
                    }
                } else {
                    files::run(command);
                }
                if graphical
                    && matches!(
                        command.split(|b| *b == b' ').next(),
                        Some(b"put" | b"rm" | b"mkdir" | b"rmdir" | b"link" | b"unlink")
                    )
                {
                    if let Some(b) = browser.as_mut() {
                        *b = browser::Browser {
                            persistent: b.persistent,
                            ..Default::default()
                        };
                    }
                    if !panel::refresh(browser.as_mut()) {
                        browser = None;
                        write(b"\nGPI error");
                    }
                }
            }
        }
        write(b"\n");
    }
}

struct Screen {
    decoder: display::Decoder,
    row: usize,
    col: usize,
    history: [[u8; 23]; 12],
    has_usb: bool,
    debug: debug::Console,
    port: Option<dwc3::Port>,
    attempted: bool,
    graphical: bool,
    diagnostics: [[u8; 23]; 7],
}
impl Screen {
    // Rows 0..9 hold the status area. Keep the prompt at the bottom when
    // the terminal fills or the GPI panel takes the lower seven rows.
    fn scroll(&mut self, limit: usize) {
        if self.row < limit {
            return;
        }
        let last = limit - 1;
        let shift = self.row - last;
        for i in 0..last - 9 {
            let line = self.history[i + shift];
            let old = &self.history[i];
            if let Some(first) = (0..23).find(|&j| old[j] != line[j]) {
                let end = (first..23).rfind(|&j| old[j] != line[j]).unwrap() + 1;
                display::draw(9 + i, first, &line[first..end]);
                self.history[i] = line;
            }
        }
        self.row = last;
    }

    fn clear_line(&mut self) {
        if self.row >= 9 {
            self.history[self.row - 9].fill(b' ');
        }
        display::draw(self.row, 0, &[b' '; 23]);
    }

    fn poll_usb(&mut self) -> Option<Action> {
        let port = self.port.as_mut()?;
        let configured = self.debug.configured;
        match port.poll(&mut self.debug) {
            Ok(key) => {
                if self.debug.configured != configured {
                    display::draw(
                        8,
                        0,
                        if self.debug.configured {
                            b"USB online "
                        } else {
                            b"USB waiting"
                        },
                    );
                }
                key
            }
            Err(reason) => {
                self.port = None;
                display::draw(8, 0, &reason);
                None
            }
        }
    }
    fn put(&mut self, byte: u8) {
        if byte == 0x14 {
            panel::present(true);
            self.graphical = true;
            if self.row >= 14 {
                self.scroll(14);
                self.clear_line();
            }
            return;
        }
        // DC2 requests the local terminal's USB copy mode.
        if byte == 0x12 {
            if self.graphical {
                panel::present(false);
                self.graphical = false;
                for (i, line) in self.diagnostics.iter().enumerate() {
                    display::draw(14 + i, 0, line);
                }
            }
            if !self.attempted {
                self.attempted = true;
                display::draw(8, 0, b"USB probe");
                if self.has_usb {
                    match dwc3::Port::start(|i, line| {
                        self.diagnostics[i] = *line;
                        display::draw(14 + i, 0, line)
                    }) {
                        Ok(port) => {
                            self.port = Some(port);
                            display::draw(8, 0, b"USB waiting");
                        }
                        Err(reason) => display::draw(8, 0, &reason),
                    }
                } else {
                    display::draw(8, 0, b"USB no device tree");
                }
            }
            return;
        }
        self.debug.put(byte);
        let Some(byte) = self.decoder.push(byte) else {
            return;
        };
        match byte {
            b'\r' => self.col = 0,
            b'\n' => {
                self.row += 1;
                self.col = 0;
                let limit = if self.graphical || (self.attempted && self.has_usb) {
                    14
                } else {
                    21
                };
                self.scroll(limit);
                self.clear_line();
            }
            _ if self.col < 23 => {
                if self.row < 9 || self.history[self.row - 9][self.col] != byte {
                    if self.row >= 9 {
                        self.history[self.row - 9][self.col] = byte;
                    }
                    display::draw(self.row, self.col, &[byte]);
                }
                self.col += 1;
            }
            _ => (),
        }
    }
}

// The console and POSIX library use the soft-float ABI. Explicit assembly
// owns the entire vector bank across this ordinary blocking IPC call.
fn fp_test() -> bool {
    let markers: [u128; 32] = core::array::from_fn(|i| (i as u128 + 1) << 64 | (32 - i) as u128);
    let mut previous = [0u128; 32];
    let mut result = [0u128; 32];
    let (old_cr, old_sr, cr, sr): (u64, u64, u64, u64);
    unsafe {
        asm!(
            ".arch_extension simd",
            "mrs {old_cr}, fpcr", "mrs {old_sr}, fpsr",
            "msr fpcr, {cr}", "msr fpsr, {sr}",
            ".irp n, 0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31",
            r"str q\n, [{previous}, #(\n * 16)]",
            r"ldr q\n, [{markers}, #(\n * 16)]",
            ".endr",
            old_cr = out(reg) old_cr, old_sr = out(reg) old_sr,
            cr = in(reg) 0x400000u64, sr = in(reg) 0x10u64,
            previous = in(reg) previous.as_mut_ptr(), markers = in(reg) markers.as_ptr(),
        );
    }
    let pid = dcpu32_user::getpid();
    unsafe {
        asm!(
            ".arch_extension simd",
            "mrs {cr}, fpcr", "mrs {sr}, fpsr",
            "msr fpcr, {old_cr}", "msr fpsr, {old_sr}",
            ".irp n, 0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31",
            r"str q\n, [{result}, #(\n * 16)]",
            r"ldr q\n, [{previous}, #(\n * 16)]",
            ".endr",
            old_cr = in(reg) old_cr, old_sr = in(reg) old_sr,
            cr = out(reg) cr, sr = out(reg) sr,
            previous = in(reg) previous.as_ptr(), result = in(reg) result.as_mut_ptr(),
        );
    }
    pid == Ok(1) && result == markers && cr == 0x400000 && sr == 0x10
}

// Exercise the real service without installing an application or touching storage.
fn event_test() -> Result<(), u32> {
    use dcpu32_user::{self as os, linux_events::*, poll::{poll, PollFd, POLLIN}, time::*};
    let mut fds = [-1; 4];
    let result = (|| {
        fds[0] = eventfd(0, os::O_NONBLOCK)?;
        fds[1] = epoll_create1(0)?;
        fds[2] = timerfd_create(CLOCK_MONOTONIC, os::O_NONBLOCK)?;
        fds[3] = timerfd_create(CLOCK_REALTIME, os::O_NONBLOCK)?;
        let [event, ep, timer, rtc] = fds;
        let mut bytes = [0; 8];
        if os::read(event, &mut bytes) != Err(os::EAGAIN)
            || os::write(event, &7u64.to_le_bytes())? != 8
            || os::read(event, &mut bytes)? != 8 || u64::from_le_bytes(bytes) != 7 {
            return Err(os::EIO);
        }
        let tag = 0x1234_5678_89ab_cdef;
        epoll_ctl(ep, EPOLL_CTL_ADD, timer, Some(EpollEvent {
            events: EPOLLIN | EPOLLONESHOT, data: tag,
        }))?;
        let mut output = [EpollEvent::default(); 2];
        let before = monotonic_micros()?;
        timerfd_settime(timer, 0, Itimerspec {
            it_value: Timespec::new(0, 20_000_000), ..Default::default()
        })?;
        if epoll_wait(ep, &mut output, 500)? != 1
            || output[0] != (EpollEvent { events: EPOLLIN, data: tag })
            || !(20_000..500_000).contains(&(monotonic_micros()? - before))
            || epoll_wait(ep, &mut output, 0)? != 0 {
            return Err(os::EIO);
        }
        // MOD reports the still-readable timer once. Leaving its count unread
        // must not produce another edge or complete a write-only poll.
        epoll_ctl(ep, EPOLL_CTL_MOD, timer, Some(EpollEvent {
            events: EPOLLIN | EPOLLET, data: tag,
        }))?;
        let mut write_only = [PollFd::new(timer, os::poll::POLLOUT)];
        let start = monotonic_micros()?;
        if epoll_wait(ep, &mut output, 0)? != 1
            || epoll_wait(ep, &mut output, 5)? != 0
            || poll(&mut write_only, 5)? != 0
            || monotonic_micros()? - start < 10_000
            || os::read(timer, &mut bytes)? != 8 || u64::from_le_bytes(bytes) != 1
            || timerfd_gettime(timer)? != Itimerspec::default() {
            return Err(os::EIO);
        }
        // Disarming a pending timer must remove its wakeup from the wait set.
        timerfd_settime(timer, 0, Itimerspec {
            it_value: Timespec::new(0, 2_000_000), ..Default::default()
        })?;
        timerfd_settime(timer, 0, Itimerspec::default())?;
        let mut canceled = [PollFd::new(timer, POLLIN)];
        if poll(&mut canceled, 5)? != 0 || os::read(timer, &mut bytes) != Err(os::EAGAIN) {
            return Err(os::EIO);
        }
        // QEMU has no PMIC. There we exercise an already expired absolute timer.
        let target = match clock_gettime(CLOCK_REALTIME) {
            Ok(now) => {
                let ns = now.tv_nsec + 20_000_000;
                Timespec::new(now.tv_sec + i64::from(ns / 1_000_000_000), ns % 1_000_000_000)
            }
            #[cfg(scripted_keys)]
            Err(os::ENOSYS) => Timespec::new(0, 1000),
            Err(e) => return Err(e),
        };
        timerfd_settime(rtc, TFD_TIMER_ABSTIME, Itimerspec { it_value: target, ..Default::default() })?;
        let mut watch = [PollFd::new(rtc, POLLIN)];
        let start = monotonic_micros()?;
        if poll(&mut watch, 500)? != 1 || watch[0].revents != POLLIN
            || monotonic_micros()? - start >= 500_000
            || os::read(rtc, &mut bytes)? != 8 || u64::from_le_bytes(bytes) != 1 {
            return Err(os::EIO);
        }
        #[cfg(not(scripted_keys))]
        {
            let after = clock_gettime(CLOCK_REALTIME)?;
            if (after.tv_sec, after.tv_nsec) < (target.tv_sec, target.tv_nsec) {
                return Err(os::EIO);
            }
        }
        Ok(())
    })();
    let mut status = result;
    for fd in fds.into_iter().rev().filter(|&fd| fd >= 0) {
        status = status.and(os::close(fd));
    }
    status
}

// Synchronous service on a single core. Anchor the counter once before
// mounting 9P so filesystem timestamps do not require per-write SPMI reads.
static mut RTC_ORIGIN: Option<(u64, u32)> = None;
fn realtime() -> Result<dcpu32_user::stat::Timespec, u32> {
    // Without a PMIC, keep the default tmpfs timestamp.
    let Some((origin, seconds)) = (unsafe { RTC_ORIGIN }) else {
        return Ok(dcpu32_user::stat::Timespec::new(0, 0));
    };
    let delta = ticks().wrapping_sub(origin);
    let hz = frequency();
    Ok(dcpu32_user::stat::Timespec::new(
        i64::from(seconds) + (delta / hz) as i64,
        ((delta % hz) * 1_000_000_000 / hz) as i32,
    ))
}

// Keep the capture off the stack of both the service and the trap handler.
static mut CAPTURE: [u32; 128 * 1024] = [0; 128 * 1024];

#[no_mangle]
extern "C" fn posix_main(board: u32) -> ! {
    if board & 1 != 0 {
        if let Some(seconds) = Pmic::probe(frequency()).and_then(|device| device.rtc()) {
            unsafe {
                RTC_ORIGIN = Some((ticks(), seconds));
                asm!("svc #11",in("x0")seconds as u64);
            }
        }
    }
    ufs::configure(board);
    let devices = board as u8;
    let server = unsafe { posix::mount() };
    let mut screen = Screen {
        decoder: Default::default(),
        row: 2,
        col: 0,
        history: [[b' '; 23]; 12],
        has_usb: devices & 2 != 0,
        port: None,
        debug: debug::Console::new().with_capture(unsafe { &mut *(&raw mut CAPTURE) }),
        attempted: false,
        graphical: false,
        diagnostics: [[b' '; 23]; 7],
    };
    screen.debug.upload_enabled = board & (1 << 25) != 0;
    screen.debug.reset_supported = devices & 4 != 0;
    unsafe {
        SCREEN = Some(screen);
    }
    let mut read_key = input::reader(board);
    // The client is blocked during each callback. Never retain a screen
    // borrow across the IPC reply, when the debug monitor can take over.
    fn with_screen<T>(f: impl FnOnce(&mut Screen) -> T) -> T {
        f(unsafe { (&mut *(&raw mut SCREEN)).as_mut().unwrap() })
    }
    posix::serve(
        server,
        |op, arg| with_screen(|screen| {
            screen.debug.calls = screen.debug.calls.wrapping_add(1);
            screen.debug.trace.rotate_left(1);
            screen.debug.trace[11] = (u64::from(op) << 32) | u64::from(arg);
        }),
        || with_screen(&mut read_key),
        |byte| with_screen(|screen| screen.put(byte)),
    )
}

// One core, masked interrupts and synchronous IPC only.
use dcpu32_user::allocator::tablet::TabletAllocator;
#[global_allocator]
static HEAP: TabletAllocator = unsafe { TabletAllocator::new() };

// Only one EL0 context owns the monitor at a time, on a single core.
static mut SCREEN: Option<Screen> = None;
// Terminal path only. CPU 0 has stopped scheduling and owns the USB port.
#[no_mangle]
unsafe extern "C" fn handoff_report(cpu: u64, stage: u64, affinity: u64) -> ! {
    if let Some(screen) = (&mut *(&raw mut SCREEN)).as_mut() {
        screen.debug.handoff_fault(cpu as u8, stage as u8, affinity as u8);
        let start = ticks();
        let limit = frequency() * 5;
        while ticks().wrapping_sub(start) < limit && screen.port.is_some() {
            let _ = screen.poll_usb();
        }
    }
    asm!("svc #6", options(noreturn))
}

fn bootloader() {
    display::draw(8, 0, b"USB bootloader         ");
    if let Some(pmic) = pm6125::Pmic::probe(frequency()) {
        pmic.request_bootloader(|| unsafe { asm!("svc #7") });
    }
    display::draw(8, 0, b"Reset failed           ");
}
#[no_mangle]
unsafe extern "C" fn monitor_main(frame: *const [u64; 34], esr: u64, far: u64) -> ! {
    let screen = (&mut *(&raw mut SCREEN)).as_mut().unwrap();
    screen.debug.registers[..34].copy_from_slice(&*frame);
    screen.debug.registers[34] = esr;
    screen.debug.registers[35] = far;
    let can_resume = matches!(esr >> 26, 0x32 | 0x3c);
    screen.debug.stopped = if can_resume { 1 } else { 2 };
    #[cfg(scripted_keys)]
    {
        if esr >> 26 == 0x3c {
            asm!("svc #5", options(noreturn));
        }
        assert_eq!(esr >> 26, 0x32);
        display::draw(3, 0, b"BREAK STEP OK");
        asm!("svc #4", options(noreturn));
    }
    #[cfg(not(scripted_keys))]
    {
        display::draw(
            8,
            0,
            if can_resume {
                b"USB stopped            "
            } else {
                b"USB client fault       "
            },
        );
        loop {
            match screen.poll_usb() {
                Some(Action::Bootloader) => bootloader(),
                Some(Action::Step) if can_resume => asm!("svc #5", options(noreturn)),
                Some(Action::Continue) if can_resume => {
                    display::draw(8, 0, b"USB online             ");
                    asm!("svc #4", options(noreturn))
                }
                _ => core::hint::spin_loop(),
            }
        }
    }
}
