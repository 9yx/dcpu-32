#![forbid(unsafe_code)]
#[cfg(unix)]
mod console;
use dcpu32::assembler::assemble;
use dcpu32::board::{Board, FileDisk};
use dcpu32::cpu::{RunState, Step};
use dcpu32::runtime::Machine;
use std::collections::VecDeque;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

const HELP: &str = "dcpu32 asm SOURCE IMAGE
dcpu32 asm-elf SOURCE APPLICATION
dcpu32 run IMAGE [STEPS] [--no-cache] [--ram-mib N] [--events FILE] [--console] [--disk FILE | --disk-ro FILE]
dcpu32 trace IMAGE [STEPS] [--no-cache] [--ram-mib N] [--events FILE] [--disk FILE | --disk-ro FILE]
Use --rtc-us UNIX_MICROSECONDS to fix the initial calendar clock for run or trace.
Both run and trace accept --user APPLICATION [--arg VALUE] [--env NAME=VALUE]. In this mode IMAGE is the trap handler.
dcpu32 elf-info APPLICATION
Event rows: COMPLETED_STEPS tick MICROSECONDS or COMPLETED_STEPS rx BYTE (decimal)";

struct Options {
    image: PathBuf,
    limit: u64,
    cached: bool,
    ram: usize,
    console: bool,
    rtc_us: Option<u64>,
    disk: Option<(PathBuf, bool)>,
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
        ram: 64 << 20,
        console: false,
        rtc_us: None,
        disk: None,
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
            "--console" if !trace => result.console = true,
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
            "--events" if result.events.is_none() => {
                result.events = Some(i.next().ok_or(HELP)?.into())
            }
            _ => return Err(format!("invalid option: {flag}\n{HELP}")),
        }
    }
    if result.console && result.events.is_some() {
        return Err("choose a replay file or the live console".into());
    }
    if result.user.is_none() && (!result.args.is_empty() || !result.env.is_empty()) {
        return Err("--arg and --env require --user".into());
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
    let epoch = match opts.rtc_us {
        Some(epoch) => epoch,
        None if opts.console => SystemTime::UNIX_EPOCH.elapsed()
            .map_err(|_| "host time precedes the Unix epoch")?
            .as_micros().try_into().map_err(|_| "host time exceeds RTC range")?,
        None => 0,
    };
    m.bus = m.bus.with_realtime_epoch(epoch);
    if let Some((path, ro)) = opts.disk {
        let disk = FileDisk::open(path, ro).map_err(|e| e.to_string())?;
        m.bus.attach_disk(Box::new(disk))?;
    }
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
            if let Some(rx) = &rx {
                let delta = last_tick.elapsed().as_micros() as u64;
                m.bus.tick(delta);
                last_tick += Duration::from_micros(delta);
                for b in rx.try_iter().take(256) {
                    m.bus.receive(b);
                }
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
            let output = m.bus.take_output();
            if !trace && !output.is_empty() {
                out.write_all(&output)?;
                out.flush()?;
            }
            if count == 0 {
                if opts.console && m.cpu.state.run == RunState::Waiting {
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
    result.map_err(|e| e.to_string())?;
    let s = &m.cpu.state;
    if !trace {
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
