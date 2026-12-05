#![forbid(unsafe_code)]
#[cfg(unix)]
mod console;
mod ethernet;
#[cfg(feature = "sdl3")]
mod hgc_monitor;
#[cfg(feature = "sdl3")]
mod monitors;
#[cfg(feature = "sdl3")]
mod virtio_monitor;
#[cfg(feature = "sdl3")]
mod speaker_audio;
#[cfg(feature = "sdl3")]
mod virtio_audio;
mod vt510;
use dcpu32::assembler::assemble;
use dcpu32::board::{Board, FileDisk};
use dcpu32::cpu::{RunState, Step};
use dcpu32::runtime::Machine;
use std::collections::VecDeque;
use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

const HELP: &str = "dcpu32 asm SOURCE IMAGE
dcpu32 asm-elf SOURCE APPLICATION
dcpu32 run IMAGE [STEPS] [--no-cache | --block-cache] [--ram-mib N] [--events FILE] [--console | --vt510 | --sdl3] [--hgc [--hgc-printer NEW_FILE]] [--virtio-gpu] [--virtio-input] [--virtio-snd] [--virtio-9p DIRECTORY] [--virtio-blk] [--virtio-net] [--disk FILE | --disk-ro FILE] [--ethernet LOCAL_ADDR PEER_ADDR]
dcpu32 trace IMAGE [STEPS] [--no-cache] [--ram-mib N] [--events FILE] [--disk FILE | --disk-ro FILE]
Use --rtc-us UNIX_MICROSECONDS to fix the initial calendar clock for run or trace.
Both run and trace accept --user APPLICATION [--arg VALUE] [--env NAME=VALUE]. In this mode IMAGE is the trap handler.
dcpu32 elf-info APPLICATION
Event rows: COMPLETED_STEPS tick MICROSECONDS or COMPLETED_STEPS rx BYTE (decimal)";

struct Options {
    image: PathBuf,
    limit: u64,
    cached: bool,
    block_cache: bool,
    ram: usize,
    console: bool,
    display: Option<vt510::Display>,
    hgc: bool,
    virtio_gpu: bool,
    virtio_input: bool,
    virtio_snd: bool,
    virtio_blk: bool,
    virtio_net: bool,
    share: Option<PathBuf>,
    hgc_printer: Option<PathBuf>,
    rtc_us: Option<u64>,
    disk: Option<(PathBuf, bool)>,
    ethernet: Option<(SocketAddr, SocketAddr)>,
    events: Option<PathBuf>,
    user: Option<PathBuf>,
    args: Vec<String>,
    env: Vec<String>,
}

fn options(args: &[String], trace: bool) -> Result<Options, String> {
    let (image, mut rest) = args.split_first().ok_or(HELP)?;
    let mut result = Options {
        image: image.into(),
        limit: 10_000_000,
        cached: true,
        block_cache: false,
        ram: 64 << 20,
        console: false,
        display: None,
        hgc: false,
        virtio_gpu: false,
        virtio_input: false,
        virtio_snd: false,
        virtio_blk: false,
        virtio_net: false,
        share: None,
        hgc_printer: None,
        rtc_us: None,
        disk: None,
        ethernet: None,
        events: None,
        user: None,
        args: vec![],
        env: vec![],
    };
    if rest.first().is_some_and(|s| !s.starts_with("--")) {
        result.limit = rest[0].parse().map_err(|_| "invalid step limit")?;
        rest = &rest[1..];
    }
    let mut i = rest.iter();
    while let Some(flag) = i.next() {
        match flag.as_str() {
            "--user" if result.user.is_none() => result.user = Some(i.next().ok_or(HELP)?.into()),
            "--arg" => result.args.push(i.next().ok_or(HELP)?.clone()),
            "--env" => result.env.push(i.next().ok_or(HELP)?.clone()),
            "--no-cache" => result.cached = false,
            "--block-cache" if !trace => result.block_cache = true,
            "--console" if !trace && result.display.is_none() => result.console = true,
            "--vt510" | "--sdl3" if !trace && !result.console && result.display.is_none() => {
                result.display = Some(if flag == "--vt510" {
                    vt510::Display::Tty
                } else {
                    vt510::Display::Sdl
                });
            }
            "--hgc" if !trace && !result.hgc => result.hgc = true,
            "--virtio-gpu" if !trace && !result.virtio_gpu => result.virtio_gpu = true,
            "--virtio-input" if !trace && !result.virtio_input => result.virtio_input = true,
            "--virtio-snd" if !trace && !result.virtio_snd => result.virtio_snd = true,
            "--virtio-blk" if !result.virtio_blk => result.virtio_blk = true,
            "--virtio-net" if !trace && !result.virtio_net => result.virtio_net = true,
            "--virtio-9p" if result.share.is_none() => result.share = Some(i.next().ok_or(HELP)?.into()),
            "--hgc-printer" if !trace && result.hgc_printer.is_none() => {
                result.hgc_printer = Some(i.next().ok_or(HELP)?.into());
            }
            "--rtc-us" if result.rtc_us.is_none() => {
                result.rtc_us = Some(
                    i.next().ok_or(HELP)?.parse().map_err(|_| "invalid RTC epoch")?
                );
            }
            "--ram-mib" => {
                let mib: usize = i
                    .next()
                    .ok_or(HELP)?
                    .parse()
                    .map_err(|_| "invalid RAM size")?;
                result.ram = mib.checked_mul(1 << 20).ok_or("invalid RAM size")?;
            }
            "--disk" | "--disk-ro" if result.disk.is_none() => {
                result.disk = Some((i.next().ok_or(HELP)?.into(), flag == "--disk-ro"));
            }
            "--ethernet" if !trace && result.ethernet.is_none() => {
                let local = i.next().ok_or(HELP)?.parse().map_err(|_| "invalid local Ethernet address")?;
                let peer = i.next().ok_or(HELP)?.parse().map_err(|_| "invalid remote Ethernet address")?;
                result.ethernet = Some((local, peer));
            }
            "--events" if result.events.is_none() => {
                result.events = Some(i.next().ok_or(HELP)?.into())
            }
            _ => return Err(format!("invalid option: {flag}\n{HELP}")),
        }
    }
    if result.block_cache && !result.cached {
        return Err("--block-cache and --no-cache are mutually exclusive".into());
    }
    if (result.console || result.display.is_some()) && result.events.is_some() {
        return Err("choose a replay file or the live console".into());
    }
    if result.ethernet.is_some() && result.events.is_some() {
        return Err("choose event replay or a live Ethernet link".into());
    }
    if result.virtio_input && !result.hgc && !result.virtio_gpu {
        return Err("--virtio-input requires an SDL3 display (--virtio-gpu or --hgc)".into());
    }
    if result.virtio_snd && !cfg!(feature = "sdl3") { return Err("--virtio-snd requires SDL3".into()); }
    if result.virtio_blk && result.disk.is_none() { return Err("--virtio-blk requires --disk or --disk-ro".into()); }
    if result.virtio_net && result.ethernet.is_none() { return Err("--virtio-net requires --ethernet LOCAL_ADDR PEER_ADDR".into()); }
    if result.hgc_printer.is_some() && !result.hgc {
        return Err("--hgc-printer requires --hgc".into());
    }
    if result.virtio_gpu && matches!(result.display, Some(vt510::Display::Sdl)) {
        return Err("choose --virtio-gpu or the --sdl3 VT510 window".into());
    }
    if result.virtio_gpu && !cfg!(feature = "sdl3") {
        return Err("--virtio-gpu requires a build with --features sdl3".into());
    }
    if result.hgc && matches!(result.display, Some(vt510::Display::Sdl)) {
        return Err("choose one SDL3 window: --hgc or --sdl3".into());
    }
    if result.hgc && !cfg!(feature = "sdl3") {
        return Err("--hgc requires a build with --features sdl3".into());
    }
    if result.user.is_none() && (!result.args.is_empty() || !result.env.is_empty()) {
        return Err("--arg and --env require --user".into());
    }
    if !trace
        && !result.console
        && !result.hgc
        && !result.virtio_gpu
        && result.display.is_none()
        && result.events.is_none()
        && io::stdin().is_terminal()
        && io::stdout().is_terminal()
        && std::env::var_os("TERM").is_none_or(|term| term != "dumb")
    {
        result.display = Some(vt510::Display::Tty);
    }
    Ok(result)
}

enum Event {
    Tick(u64),
    Rx(u8),
}
fn read_events(path: Option<PathBuf>) -> Result<VecDeque<(u64, Event)>, String> {
    let mut events = VecDeque::new();
    if let Some(path) = path {
        let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
        for (i, line) in text.lines().enumerate() {
            let mut fields = line.split('#').next().unwrap_or("").split_whitespace();
            let Some(first) = fields.next() else { continue };
            let invalid = || format!("invalid event at line {}", i + 1);
            let at: u64 = first.parse().map_err(|_| invalid())?;
            let kind = fields.next().ok_or_else(invalid)?;
            let value = fields.next().ok_or_else(invalid)?;
            let event = match kind {
                "tick" => Event::Tick(value.parse().map_err(|_| invalid())?),
                "rx" => Event::Rx(value.parse().map_err(|_| invalid())?),
                _ => return Err(invalid()),
            };
            if fields.next().is_some() || events.back().is_some_and(|(old, _)| *old > at) {
                return Err(invalid());
            }
            events.push_back((at, event));
        }
    }
    Ok(events)
}

fn terminal_input() -> mpsc::Receiver<u8> {
    let (tx, rx) = mpsc::sync_channel(256);
    std::thread::spawn(move || {
        let mut input = io::stdin().lock();
        let mut chunk = [0; 256];
        while let Ok(n) = input.read(&mut chunk) {
            if n == 0 {
                break;
            }
            for &byte in &chunk[..n] {
                if tx.send(byte).is_err() {
                    return;
                }
            }
        }
    });
    rx
}

fn kernel_image(path: &Path, ram: usize) -> Result<Vec<u8>, String> {
    if !(16 << 20..=1 << 30).contains(&ram) {
        return Err("RAM must be 16..=1024 MiB".into());
    }
    let file = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    if len > ram as u64 {
        return Err("kernel image exceeds guest RAM".into());
    }
    let mut bytes = Vec::new();
    file.take(ram as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > ram {
        return Err("kernel image exceeds guest RAM".into());
    }
    Ok(bytes)
}

fn execute(opts: Options, trace: bool) -> Result<(), String> {
    let replay = opts.events.is_some();
    let live = !replay && (opts.console || opts.display.is_some() || opts.hgc || opts.virtio_gpu || opts.virtio_snd || opts.ethernet.is_some());
    let mut events = read_events(opts.events)?;
    let kernel = kernel_image(&opts.image, opts.ram)?;
    let mut m = if let Some(path) = &opts.user {
        let elf = fs::read(path).map_err(|e| e.to_string())?;
        let mut args = vec![path.to_string_lossy().into_owned()];
        args.extend(opts.args);
        dcpu32::user::load(opts.ram, &kernel, &elf, &args, &opts.env, opts.cached)?
    } else {
        Machine::new(Board::new(opts.ram, &kernel)?, opts.cached)
    };
    m.cpu.set_block_cache(opts.block_cache);
    let epoch = match opts.rtc_us {
        Some(epoch) => epoch,
        None if live => SystemTime::UNIX_EPOCH.elapsed()
            .map_err(|_| "host time precedes the Unix epoch")?
            .as_micros().try_into().map_err(|_| "host time exceeds RTC range")?,
        None => 0,
    };
    m.bus = m.bus.with_realtime_epoch(epoch);
    if let Some((path, ro)) = opts.disk {
        let disk = FileDisk::open(path, ro).map_err(|e| e.to_string())?;
        if opts.virtio_blk { m.bus.attach_virtio_blk(Box::new(disk))?; }
        else { m.bus.attach_disk(Box::new(disk))?; }
    }
    if let Some(path) = opts.share {
        m.bus.attach_virtio_9p(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    if opts.virtio_input { m.bus.attach_virtio_input(); }
    if opts.virtio_snd { m.bus.attach_virtio_sound(); }
    #[cfg(feature = "sdl3")]
    let mut pcm_audio = opts.virtio_snd.then(virtio_audio::PcmAudio::open).transpose().map_err(|e| e.to_string())?;
    let ethernet = opts.ethernet.map(|(local, peer)| {
        let link = ethernet::Link::bind(local, peer)
            .map_err(|error| format!("Ethernet {local} -> {peer}: {error}"))?;
        if opts.virtio_net { m.bus.attach_virtio_net(); } else { m.bus.attach_ethernet(); }
        Ok::<_, String>(link)
    }).transpose()?;
    #[cfg(feature = "sdl3")]
    let gpu_canvas = opts.virtio_gpu.then(virtio_monitor::open_canvas).transpose()?;
    #[cfg(feature = "sdl3")]
    let gpu_textures = gpu_canvas.as_ref().map(|canvas| canvas.texture_creator());
    #[cfg(feature = "sdl3")]
    let mut monitor = monitors::Monitors::open(opts.hgc,
        gpu_canvas.zip(gpu_textures.as_ref()).map(virtio_monitor::Monitor::new))?;
    #[cfg(feature = "sdl3")]
    let mut speaker_audio = opts.hgc.then(speaker_audio::SpeakerAudio::open).and_then(|result| {
        result.map_err(|error| eprintln!("speaker audio unavailable: {error}")).ok()
    });
    if opts.hgc {
        m.bus.attach_hgc();
    }
    if opts.virtio_gpu {
        m.bus.attach_virtio_gpu();
    }
    let mut printer = opts
        .hgc_printer
        .map(|path| {
            fs::File::create_new(&path)
                .map(io::BufWriter::new)
                .map_err(|e| format!("{}: {e}", path.display()))
        })
        .transpose()?;
    let mut terminal = opts.display.map(vt510::Session::open).transpose()?;
    let mut closed = false;
    #[cfg(unix)]
    let _console_mode = if opts.console {
        console::ConsoleMode::enter().map_err(|err| err.to_string())?
    } else {
        None
    };
    let rx = opts.console.then(terminal_input);
    let mut last_tick = Instant::now();
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut line = String::with_capacity(256);
    let mut steps = 0;
    let mut retired = 0;
    let result = (|| -> io::Result<()> {
        while steps < opts.limit && !matches!(m.cpu.state.run, RunState::Halted | RunState::Fatal) {
            while events.front().is_some_and(|(at, _)| *at == steps) {
                match events.pop_front().unwrap().1 {
                    Event::Tick(delta) => m.bus.tick(delta),
                    Event::Rx(b) => m.bus.receive(b),
                }
            }
            if let Some(display) = &mut terminal {
                if !display.poll(&mut m.bus)? {
                    closed = true;
                    break;
                }
            }
            if live {
                let delta = last_tick.elapsed().as_micros() as u64;
                m.bus.tick(delta);
                last_tick += Duration::from_micros(delta);
            }
            #[cfg(feature = "sdl3")]
            if let Some(monitor) = &mut monitor {
                if !monitor.update(&mut m.bus)? {
                    closed = true;
                    break;
                }
            }
            if let Some(rx) = &rx {
                for b in rx.try_iter().take(256) {
                    m.bus.receive(b);
                }
            }
            if let Some(link) = &ethernet {
                link.receive(&mut m.bus)?;
            }
            let next = events
                .front()
                .map_or(opts.limit, |(at, _)| (*at).min(opts.limit));
            let budget = (next - steps).min(4096);
            let (count, done) = if trace {
                line.clear();
                let step = m.trace_step(&mut line).expect("writing to a String");
                out.write_all(line.as_bytes())?;
                ((step != Step::Idle) as u64, (step == Step::Retired) as u64)
            } else {
                m.run(budget)
            };
            steps += count;
            retired += done;
            if let Some(link) = &ethernet {
                link.transmit(&mut m.bus)?;
            }
            #[cfg(feature = "sdl3")]
            if let Some(audio) = &mut pcm_audio { audio.drain(&mut m.bus).map_err(io::Error::other)?; }
            #[cfg(feature = "sdl3")]
            if let Some(audio) = &mut speaker_audio {
                if let Err(error) = audio.drain(|| m.bus.take_speaker_playback()) {
                    eprintln!("speaker audio stopped: {error}");
                    speaker_audio = None;
                }
            }
            #[cfg(feature = "sdl3")]
            let discard_speaker = speaker_audio.is_none();
            #[cfg(not(feature = "sdl3"))]
            let discard_speaker = true;
            if discard_speaker {
                while m.bus.take_speaker_playback().is_some() {}
            }
            if let Some(hgc) = m.bus.hgc_mut() {
                let printed = hgc.take_printed();
                if let Some(printer) = &mut printer {
                    printer.write_all(&printed)?;
                }
            }
            let output = m.bus.take_output();
            if !trace && !output.is_empty() {
                if let Some(display) = &mut terminal {
                    display.write(&output, &mut m.bus);
                } else {
                    out.write_all(&output)?;
                    out.flush()?;
                }
            }
            if count == 0 {
                if live && m.cpu.state.run == RunState::Waiting {
                    std::thread::sleep(Duration::from_millis(1));
                } else {
                    break;
                }
            }
        }
        out.flush()
    })();
    m.bus
        .flush_disk()
        .map_err(|e| format!("persist disk: {e}"))?;
    if let Some(printer) = &mut printer {
        printer
            .flush()
            .map_err(|e| format!("write HGC printer output: {e}"))?;
    }
    result.map_err(|e| e.to_string())?;
    if closed {
        return Ok(());
    }
    let s = &m.cpu.state;
    if !trace {
        if s.run == RunState::Halted {
            #[cfg(feature = "sdl3")]
            if let Some(monitor) = &mut monitor {
                monitor
                    .show_final(&mut m.bus)
                    .map_err(|e| e.to_string())?;
            }
            if !opts.hgc && !opts.virtio_gpu {
                if let Some(display) = &mut terminal {
                    display.show_final()?;
                }
            }
        }
        drop(terminal); // restore cooked mode before reporting the CPU state
        eprintln!(
            "{:?} steps={} retired={} PC={:#010x} A={:#010x} cause={:#x} badaddr={:#010x}",
            s.run,
            steps,
            retired,
            s.pc,
            s.reg(0),
            s.cause,
            s.badaddr
        );
        if s.run != RunState::Halted {
            return Err("execution ended before HALT".into());
        }
    }
    Ok(())
}

fn command() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--help" | "-h" | "help") => {
            println!("{HELP}");
            Ok(())
        }
        Some("asm" | "asm-elf") if args.len() == 3 => {
            let src = fs::read_to_string(&args[1]).map_err(|e| e.to_string())?;
            let image = if args[0] == "asm-elf" {
                let code = dcpu32::assembler::assemble_at(&src, dcpu32::user::PROGRAM_BASE)?;
                dcpu32::user::executable(&code)?
            } else {
                assemble(&src)?
            };
            fs::write(&args[2], image).map_err(|e| e.to_string())
        }
        Some("run" | "trace") => {
            let trace = args[0] == "trace";
            execute(options(&args[1..], trace)?, trace)
        }
        Some("elf-info") if args.len() == 2 => {
            let bytes = fs::read(&args[1]).map_err(|e| e.to_string())?;
            let image = dcpu32::elf::Image::parse(&bytes).map_err(|e| e.to_string())?;
            let layout = image
                .validate(&dcpu32::elf::LoadOptions::new(0x8000_0000))
                .map_err(|e| e.to_string())?;
            println!(
                "entry={:#010x} segments={} SP={:#010x}",
                layout.entry(),
                layout.segments().len(),
                layout.stack_top()
            );
            Ok(())
        }
        _ => Err(HELP.into()),
    }
}

fn main() -> std::process::ExitCode {
    match command() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}
