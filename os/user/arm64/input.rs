//! Console input adapter. The POSIX service invokes it only for READ_KEY.
use super::{bootloader, clock, debug, display, frequency, himax, ticks, Action, Pmic, Screen};
use super::controls::{Key, Keys};
#[cfg(scripted_keys)]
use super::scripted;
use core::arch::asm;

pub(super) fn reader(board: u32) -> impl FnMut(&mut Screen) -> ([u8; debug::LINE_BYTES], usize) {
    let devices = board as u8;
    let gpu = (board >> 8) as u16;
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
    move |screen| {
        let mut input = [0u8; debug::LINE_BYTES];
        let mut len = 0;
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
        (input, len)
    }
}
