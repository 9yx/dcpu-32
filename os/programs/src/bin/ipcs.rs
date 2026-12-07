#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;

use alloc::{format, string::String};
use dcpu32_programs::{calendar::{with_timezone, LocalTime}, calendar_format, io::{diagnostic, number}, startup::Startup};
use dcpu32_user::{
    EINVAL, accounts::{getgrgid, getpwuid}, calendar::TimeZone,
    ipc_status::{Entry, Facility, FIRST_EVENT, SECOND_EVENT, Snapshot, WAIT_RECEIVE, WAIT_SEND},
    time::{CLOCK_REALTIME, clock_gettime},
};
use lines::BufferedOutput;

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"ipcs";
const FACILITIES: [Facility; 3] = [Facility::Queue, Facility::Memory, Facility::Semaphore];

#[derive(Default)]
struct Options {
    facilities: u32,
    creators: bool,
    usage: bool,
    limits: bool,
    processes: bool,
    times: bool,
}

fn run(start: &Startup<'_>) -> i32 {
    let Some(options) = parse(start) else {
        diagnostic(NAME, b"", b"usage: ipcs [-qms] [-a|-bcopt]");
        return 2;
    };
    let Ok(snapshot) = Snapshot::read(options.facilities) else {
        diagnostic(NAME, b"", b"cannot read System V IPC status");
        return 1;
    };
    let timezone = start.environment().find_map(|value| value.strip_prefix(b"TZ=")).unwrap_or_default();
    let Ok(now) = clock_gettime(CLOCK_REALTIME) else {
        diagnostic(NAME, b"", b"cannot read clock");
        return 1;
    };
    let mut output = BufferedOutput::new(1);
    let result = with_timezone(timezone, |timezone| {
        output.append(b"IPC status from POSIX service as of ")?;
        write_time(&mut output, Some(now.tv_sec), timezone, true)?;
        for facility in FACILITIES {
            if options.facilities & facility.mask() != 0 {
                write_facility(&mut output, &snapshot, facility, &options, timezone)?;
            }
        }
        output.flush()
    }).unwrap_or(Err(EINVAL));
    if result.is_err() {
        diagnostic(NAME, b"", b"cannot write IPC report");
        return 1;
    }
    0
}

fn parse(start: &Startup<'_>) -> Option<Options> {
    let mut options = Options::default();
    let mut args = start.operands();
    while let Some(word) = args.next() {
        if word == b"--" {
            if args.next().is_some() { return None; }
            break;
        }
        let flags = word.strip_prefix(b"-")?;
        if flags.is_empty() { return None; }
        for &flag in flags {
            match flag {
                b'q' => options.facilities |= Facility::Queue.mask(),
                b'm' => options.facilities |= Facility::Memory.mask(),
                b's' => options.facilities |= Facility::Semaphore.mask(),
                b'b' => options.limits = true,
                b'c' => options.creators = true,
                b'o' => options.usage = true,
                b'p' => options.processes = true,
                b't' => options.times = true,
                b'a' => {
                    options.creators = true;
                    options.usage = true;
                    options.limits = true;
                    options.processes = true;
                    options.times = true;
                }
                _ => return None,
            }
        }
    }
    if options.facilities == 0 { options.facilities = Facility::ALL; }
    Some(options)
}

fn write_facility(
    output: &mut BufferedOutput, snapshot: &Snapshot, facility: Facility,
    options: &Options, timezone: &TimeZone<'_>,
) -> Result<(), u32> {
    let (active, absent): (&[u8], &[u8]) = match facility {
        Facility::Queue => (b"Message Queues:\n", b"Message Queue facility not in system.\n"),
        Facility::Memory => (b"Shared Memory:\n", b"Shared Memory facility not in system.\n"),
        Facility::Semaphore => (b"Semaphores:\n", b"Semaphore facility not in system.\n"),
    };
    if !snapshot.used(facility) { return output.append(absent); }

    output.append(b"T ID KEY MODE OWNER GROUP")?;
    if options.creators { output.append(b" CREATOR CGROUP")?; }
    if options.usage {
        output.append(match facility {
            Facility::Queue => b" CBYTES QNUM", Facility::Memory => b" NATTCH", Facility::Semaphore => b"",
        })?;
    }
    if options.limits {
        output.append(match facility {
            Facility::Queue => b" QBYTES", Facility::Memory => b" SEGSZ", Facility::Semaphore => b" NSEMS",
        })?;
    }
    if options.processes {
        output.append(match facility {
            Facility::Queue => b" LSPID LRPID", Facility::Memory => b" CPID LPID", Facility::Semaphore => b"",
        })?;
    }
    if options.times {
        output.append(match facility {
            Facility::Queue => b" STIME RTIME", Facility::Memory => b" ATIME DTIME", Facility::Semaphore => b" OTIME",
        })?;
        output.append(b" CTIME")?;
    }
    output.append(b"\n")?;
    output.append(active)?;
    for entry in snapshot.entries(facility) {
        write_entry(output, entry, options, timezone)?;
    }
    Ok(())
}

fn write_entry(output: &mut BufferedOutput, entry: Entry, options: &Options, timezone: &TimeZone<'_>) -> Result<(), u32> {
    let facility = entry.facility;
    let kind = match facility { Facility::Queue => 'q', Facility::Memory => 'm', Facility::Semaphore => 's' };
    let permissions = entry.permissions;
    let mut mode = *b"-----------";
    if entry.flags & WAIT_SEND != 0 { mode[0] = b'S'; }
    if entry.flags & WAIT_RECEIVE != 0 { mode[1] = b'R'; }
    for (index, field) in mode[2..].chunks_exact_mut(3).enumerate() {
        let bits = permissions.mode >> (6 - index * 3);
        if bits & 4 != 0 { field[0] = b'r'; }
        if bits & 2 != 0 { field[1] = if facility == Facility::Semaphore { b'a' } else { b'w' }; }
    }
    output.append(format!("{kind} {} 0x{:x} ", entry.id, entry.key as u32).as_bytes())?;
    output.append(&mode)?;
    account(output, permissions.owner, true)?;
    account(output, permissions.group, false)?;
    if options.creators {
        account(output, permissions.creator, true)?;
        account(output, permissions.creator_group, false)?;
    }
    if options.usage {
        if facility == Facility::Queue { decimal(output, entry.outstanding_bytes)?; }
        if facility != Facility::Semaphore { decimal(output, entry.count)?; }
    }
    if options.limits {
        decimal(output, if facility == Facility::Semaphore { entry.count } else { entry.limit })?;
    }
    if options.processes && facility != Facility::Semaphore {
        for pid in entry.pids { decimal(output, pid as u32)?; }
    }
    if options.times {
        let times = if facility == Facility::Semaphore { 1 } else { 2 };
        for index in 0..times {
            let recorded = entry.flags & (if index == 0 { FIRST_EVENT } else { SECOND_EVENT }) != 0;
            write_time(output, recorded.then_some(entry.times[index]), timezone, false)?;
        }
        write_time(output, Some(entry.change_time), timezone, false)?;
    }
    output.append(b"\n")
}

fn decimal(output: &mut BufferedOutput, value: u32) -> Result<(), u32> {
    output.append(b" ")?;
    output.append(number(value as u64, &mut [0; 20]))
}

fn account(output: &mut BufferedOutput, id: u32, user: bool) -> Result<(), u32> {
    let mut record = [0; 1024];
    let name = if user {
        getpwuid(id, &mut record).ok().flatten().map(|account| account.name)
    } else {
        getgrgid(id, &mut record).ok().flatten().map(|account| account.name)
    };
    if let Some(name) = name {
        output.append(b" ")?;
        output.append(name.to_bytes())
    } else {
        decimal(output, id)
    }
}

fn write_time(output: &mut BufferedOutput, seconds: Option<i64>, timezone: &TimeZone<'_>, full: bool) -> Result<(), u32> {
    if !full { output.append(b" ")?; }
    let Some(seconds) = seconds else { return output.append(b"no-entry"); };
    let time = LocalTime::from_zone(seconds, timezone).ok_or(EINVAL)?;
    let mut rendered = String::new();
    let pattern = if full { "%a %b %e %H:%M:%S %Z %Y" } else { "%H:%M:%S" };
    calendar_format::format(&mut rendered, pattern, &time).map_err(|_| EINVAL)?;
    if full {
        output.append(rendered.as_bytes())?;
        output.append(b"\n")
    } else {
        output.append(rendered.strip_prefix('0').unwrap_or(&rendered).as_bytes())
    }
}
