#![no_std]
#![no_main]
use core::arch::{asm, global_asm};
use dcpu32_user::{
    console_requests as request,
    ninep::{ArchiveMount, TerminalConnection},
};

mod browser;
#[path = "../../arch/arm64/controls.rs"]
mod controls;
mod debug;
#[path = "../../arch/arm64/display.rs"]
mod display;
#[path = "../../arch/arm64/dwc3.rs"]
mod dwc3;
mod executable;
mod files;
#[path = "../../arch/arm64/himax.rs"]
mod himax;
mod loader;
mod panel;
#[path = "../../arch/arm64/pm6125.rs"]
mod pm6125;
mod touch;
mod ufs;
mod volume;
use controls::{clock, Key, Keys};
use debug::Action;
#[cfg(not(scripted_keys))]
use pm6125::Pmic;
use pm6125::{frequency, ticks};
#[cfg(scripted_keys)]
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
    "b exec_main"
);
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    unsafe { asm!("svc #2", options(noreturn)) }
}

use request::ipc;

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
    let mut selected = 0;
    let mut graphical = false;
    let mut browser: Option<browser::Browser> = None;
    let start = ticks();
    request::no_echo().unwrap();
    write(b"POSIX / 9P2000.L\n\n\n\nVOL +/-  select\nPOWER    run\n\n");
    let mut apps = loader::Loader::new();
    #[cfg(scripted_keys)]
    unsafe {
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
        assert_eq!(run(b"proctest timer"), Some(0));
        assert_eq!(run(b"proctest orphan"), Some(0));
        assert_eq!(run(b"true"), Some(0));
        assert_eq!(run(b"proctest slots"), Some(0));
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
                let (rc, ctrl, rp, wp, st, irq, cp, fault): (u32,u32,u32,u32,u32,u32,u32,u32);
                macro_rules! report {
                    ($svc:literal) => {
                        asm!($svc, out("x0") rc, out("x1") ctrl, out("x2") rp, out("x3") wp,
                            out("x4") st, out("x5") irq, out("x6") cp, out("x7") fault)
                    };
                }
                unsafe {
                    match command {
                        b"gpuroute" => report!("svc #27"),
                        b"gpustart" => report!("svc #28"),
                        b"gpufault" => report!("svc #31"),
                        b"gpuwrite" => report!("svc #32"),
                        b"gpufill" => report!("svc #33"),
                        _ => report!("svc #29"),
                    }
                }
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
                let rc: u64;
                unsafe { asm!("svc #26", out("x0") rc) };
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

static mut TERMINAL: TerminalConnection = TerminalConnection::new();
// Keep the capture off the stack of both the service and the trap handler.
static mut CAPTURE: [u32; 128 * 1024] = [0; 128 * 1024];
static mut FRAME: [u8; 512] = [0; 512];
static mut MOUNT: ArchiveMount =
    ArchiveMount::devices(unsafe { &mut *(&raw mut FRAME) }, files::devices)
        .with_terminal(unsafe { &mut *(&raw mut TERMINAL) });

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
    let gpu = (board >> 8) as u16;
    use dcpu32_user::server::{MessageQueueService, SemaphoreSetService};
    static mut QUEUES: MessageQueueService = MessageQueueService::new(realtime);
    static mut SETS: SemaphoreSetService = SemaphoreSetService::new(realtime);
    let server = unsafe { &mut *(&raw mut files::SERVER) };
    server.install_message_queues(unsafe { &mut *(&raw mut QUEUES) });
    server.install_semaphore_sets(unsafe { &mut *(&raw mut SETS) });
    server
        .mount_devices_from(unsafe { &mut *(&raw mut MOUNT) }, 2)
        .unwrap();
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
    let hz = frequency();
    #[cfg(not(scripted_keys))]
    let start = ticks();
    // Scripted input starts once the boot-time application tests have finished.
    #[cfg(scripted_keys)]
    let mut script_start = None;

    let mut keys = Keys::default();
    let mut pmic = None;
    let mut sensor =
        (devices & 8 != 0 && matches!(devices >> 4, 1 | 2)).then(himax::Sensor::default);
    if let Some(s) = sensor.as_mut() {
        display::draw(8, 0, b"Himax startup");
        s.initialize(hz, devices >> 4);
    }
    let mut last = u64::MAX;
    loop {
        while let Some((pid, reply)) = server.next_pipe_reply() {
            ipc(3, pid, reply);
        }
        let (caller, req) = request::receive();
        if caller == 0 {
            server.process_exited(req[0]);
            continue;
        }
        // The application is blocked until our reply. Its trap handler
        // uses the same port only after this borrow ends.
        let screen = unsafe { (&mut *(&raw mut SCREEN)).as_mut().unwrap() };
        screen.debug.calls = screen.debug.calls.wrapping_add(1);
        screen.debug.trace.rotate_left(1);
        screen.debug.trace[11] = (u64::from(req[0]) << 32) | u64::from(req[1]);
        let mut input = [0u8; debug::LINE_BYTES];
        let mut len = 0;
        if caller == 1 && req == request::READ_KEY {
            let frame: *const [u64; 34];
            unsafe {
                asm!("svc #3",out("x0")frame);
                screen.debug.registers[..34].copy_from_slice(&*frame);
            }
            screen.debug.stopped = 0;
            screen.debug.registers[34..].fill(0);
            if last == u64::MAX {
                if screen.has_usb {
                    screen.put(0x12);
                }
                display::draw(4, 0, b"UP     00:00:00");
                if devices & 1 != 0 {
                    pmic = Pmic::probe(hz);
                }
                display::draw(
                    5,
                    0,
                    if pmic.is_some() {
                        b"PM6125 detected"
                    } else {
                        b"Keys unavailable"
                    },
                );
            }
            #[cfg(scripted_keys)]
            if last == u64::MAX {
                last -= 1;
                len = 22;
                input[..22].copy_from_slice(b":echo 123456789012345\n");
            }
            while len == 0 {
                let now = ticks();
                #[cfg(scripted_keys)]
                let start = *script_start.get_or_insert(now);
                let sec = (now - start) / hz;
                if sec != last {
                    last = sec;
                    #[cfg(scripted_keys)]
                    if let Some(line) = scripted::command(sec) {
                        len = line.len();
                        input[..len].copy_from_slice(line);
                        break;
                    }
                    if let Some(port) = screen.port.as_ref().filter(|_| !screen.graphical) {
                        for (row, line) in port.status().iter().enumerate() {
                            let i = [0, 1, 2, 6][row];
                            screen.diagnostics[i] = *line;
                            display::draw(14 + i, 0, line);
                        }
                    }
                    display::draw(4, 7, &clock(sec));
                    if let Some(t) = pmic.as_ref().and_then(Pmic::rtc) {
                        display::draw(5, 0, b"RTC    ");
                        display::draw(5, 7, &clock(u64::from(t) % 86400));
                    }
                }
                if let Some((x, y)) = sensor.as_mut().and_then(himax::Sensor::poll) {
                    input[..6].copy_from_slice(&[
                        b't',
                        32 + (x / 64) as u8,
                        32 + (x % 64) as u8,
                        32 + (y / 64) as u8,
                        32 + (y % 64) as u8,
                        10,
                    ]);
                    len = 6;
                    break;
                }
                let local = pmic
                    .as_ref()
                    .and_then(Pmic::keys)
                    .and_then(|b| keys.sample(b));
                let mut pressed = local.map(Action::Key);
                while pressed.is_none() && ticks() - now < hz / 100 {
                    pressed = screen.poll_usb();
                    core::hint::spin_loop();
                }
                if let Some(key) = pressed {
                    if key == Action::Bootloader {
                        bootloader();
                        continue;
                    }
                    if let Action::Line(line, n) = key {
                        let query = match &line[..n] {
                            b":touch\n" => b'T',
                            b":tstat\n" => b'S',
                            b":tinfo\n" => b'I',
                            b":tmode\n" => b'M',
                            b":tfwst\n" => b'F',
                            b":tdiag\n" => b'D',
                            _ => 0,
                        };
                        if matches!(&line[..n], b":gpusmmu\n" | b":gpubank\n") {
                            let bank = &line[..n] == b":gpubank\n";
                            let (ok, a, b, c, d, e, f, g): (u64, u32, u32, u32, u32, u32, u32, u32);
                            unsafe {
                                macro_rules! report {
                                    ($svc:literal) => {
                                        asm!($svc, out("x0") ok, out("x1") a, out("x2") b, out("x3") c,
                                            out("x4") d, out("x5") e, out("x6") f, out("x7") g)
                                    };
                                }
                                if bank { report!("svc #24"); } else { report!("svc #23"); }
                            }
                            len = debug::smmu_reply(&mut input, bank, (ok == 1).then_some([a,b,c,d,e,f,g]));
                        } else if &line[..n] == b":gpuread\n" {
                            let (ok, status, a, b): (u64, u32, u32, u32);
                            unsafe {
                                asm!("svc #22", out("x0") ok, out("x1") status, out("x2") a, out("x3") b);
                            }
                            len = debug::gpu_sample(&mut input, (ok == 1).then_some([status, a, b]));
                        } else if matches!(&line[..n], b":gpuclk\n" | b":gputree\n") {
                            let start = &line[..n] == b":gpuclk\n";
                            let (rc, a, b, c, d, e, f): (u32, u32, u32, u32, u32, u32, u32);
                            unsafe {
                                if start {
                                    asm!("svc #21", out("x0") rc, out("x1") a, out("x2") b, out("x3") c,
                                        out("x4") d, out("x5") e, out("x6") f);
                                } else {
                                    asm!("svc #20", out("x0") rc, out("x1") a, out("x2") b, out("x3") c,
                                        out("x4") d, out("x5") e, out("x6") f);
                                }
                            }
                            len = debug::clock_reply(&mut input, start, [rc, a,b,c,d,e,f]);
                        } else if matches!(&line[..n], b":gpucx\n" | b":gpugx\n") {
                            let status: u64;
                            let gx = line[4] == b'g';
                            if gx {
                                unsafe { asm!("svc #19", out("x0") status) };
                            } else {
                                unsafe { asm!("svc #18", out("x0") status) };
                            }
                            input[0] = if gx { b'Y' } else { b'X' };
                            let reply: &[u8] = match status {
                                1 if gx => b"GX power on\n",
                                1 => b"CX power on\n",
                                2 => b"GPU state refused\n",
                                3 => b"GPU timings restored\n",
                                4 => b"GPU restore failed\n",
                                5 => b"GPU power timeout\n",
                                _ => b"GPU needs RPM vote\n",
                            };
                            len = 1 + reply.len();
                            input[1..len].copy_from_slice(reply);
                        } else if &line[..n] == b":rpmhdr\n" {
                            let (a,b,c,d,e,f,g,h): (u32,u32,u32,u32,u32,u32,u32,u32);
                            unsafe {
                                asm!("svc #17", out("x0") a, out("x1") b, out("x2") c, out("x3") d,
                                    out("x4") e, out("x5") f, out("x6") g, out("x7") h);
                            }
                            len = debug::rpm_headers(&mut input, [a,b,c,d,e,f,g,h]);
                        } else if matches!(&line[..n], b":gpulink\n" | b":gpuvote\n") {
                            let status: u64;
                            if &line[..n] == b":gpuvote\n" {
                                input[0] = b'V';
                                unsafe { asm!("svc #16", out("x0") status) };
                            } else {
                                input[0] = b'L';
                                unsafe { asm!("svc #15", out("x0") status) };
                            }
                            let reply: &[u8] = match status {
                                1 => b"RPM channel open\n",
                                2 => b"RPM S3 floor 64 accepted\n",
                                3 => b"RPM bad cursors\n",
                                4 => b"RPM busy\n",
                                5 => b"RPM timeout\n",
                                6 => b"RPM protocol error\n",
                                7 => b"RPM request rejected\n",
                                8 => b"RPM stale reply\n",
                                9 => b"RPM stopped\n",
                                10 => b"RPM open channel first\n",
                                _ => b"RPM unavailable\n",
                            };
                            len = 1 + reply.len();
                            input[1..len].copy_from_slice(reply);
                        } else if &line[..n] == b":gpurpm\n" {
                            let (ok, tx, tx_len, rx, rx_len): (u64, u32, u32, u32, u32);
                            unsafe {
                                asm!("svc #14", out("x0") ok, out("x1") tx, out("x2") tx_len,
                                    out("x3") rx, out("x4") rx_len);
                            }
                            len = debug::rpm_reply(&mut input, (ok == 1).then_some([tx, tx_len, rx, rx_len]));
                        } else if &line[..n] == b":gpuset\n" {
                            let status: u64;
                            unsafe { asm!("svc #13", out("x0") status) };
                            let reply: &[u8] = match status {
                                1 => b"PGPUCC timings ready\n",
                                2 => b"PGPUCC state refused\n",
                                3 => b"PGPUCC restored\n",
                                4 => b"PGPUCC restore failed\n",
                                _ => b"PGPUCC unavailable\n",
                            };
                            len = reply.len();
                            input[..len].copy_from_slice(reply);
                        } else if &line[..n] == b":gpucc\n" {
                            let (ok, cx, hw, gx, ahb, gfx, cfg, gmu): (u64, u32, u32, u32, u32, u32, u32, u32);
                            unsafe {
                                asm!("svc #12", out("x0") ok, out("x1") cx, out("x2") hw,
                                    out("x3") gx, out("x4") ahb, out("x5") gfx,
                                    out("x6") cfg, out("x7") gmu);
                            }
                            len = debug::gpucc_reply(&mut input, (ok == 1).then_some([cx, hw, gx, ahb, gfx, cfg, gmu]));
                        } else if &line[..n] == b":gpu\n" {
                            input[..22].copy_from_slice(b"GGPU FDT 0000 CPU GPI\n");
                            for (i, digit) in input[9..13].iter_mut().enumerate() {
                                *digit =
                                    b"0123456789ABCDEF"[usize::from((gpu >> (12 - 4 * i)) & 15)];
                            }
                            len = 22;
                        } else if query != 0 {
                            input[0] = query;
                            input[1..21].copy_from_slice(
                                &sensor
                                    .as_mut()
                                    .map(|s| s.status(query))
                                    .unwrap_or(*b"No Himax device tree"),
                            );
                            input[21] = 10;
                            len = 22;
                        } else {
                            input = line;
                            len = n;
                        }
                        break;
                    }
                    input[0] = match key {
                        Action::Break => b'b',
                        Action::Key(Key::Up) => b'u',
                        Action::Key(Key::Down) => b'd',
                        Action::Key(Key::Power) => b'p',
                        _ => continue,
                    };
                    input[1] = b'\n';
                    len = 2;
                    break;
                }
            }
        }
        let mut bytes = input[..len].iter().copied();
        let Some(reply) = server.request(caller, req, |b| screen.put(b), |_| Ok(bytes.next()))
        else {
            assert!(request::defer(caller));
            continue;
        };
        server
            .complete_shared_memory_reply(caller, caller, req, reply)
            .unwrap();
        ipc(3, caller, reply);
    }
}

// One core, masked interrupts and synchronous IPC only.
use dcpu32_user::allocator::tablet::TabletAllocator;
#[global_allocator]
static HEAP: TabletAllocator = unsafe { TabletAllocator::new() };

// Only one EL0 context owns the monitor at a time, on a single core.
static mut SCREEN: Option<Screen> = None;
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
