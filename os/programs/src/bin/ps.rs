#![no_std]
#![no_main]
extern crate alloc;

#[path = "ps/namelist.rs"]
mod namelist;

use alloc::{string::String, vec::Vec};
use core::fmt::Write;
use dcpu32_programs::{
    accounts, calendar::{resolve_timezone, LocalTime}, calendar_format,
    io::{diagnostic, number, read_bounded_file, write_all}, startup::Startup,
};
use dcpu32_user::{
    allocator::Allocator,
    calendar::TimeZone,
    getpid,
    process::{arguments, snapshot, snapshot_long, snapshot_with_memory, snapshot_with_start_time,
        ProcessStatus, ARGUMENT_BYTES, MAX_TASKS},
    resource::NZERO,
    vm::PAGE_SIZE,
};
use namelist::Namelist;

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: Allocator = Allocator;

#[derive(Clone, Copy)]
enum Selection {
    All,
    Console,
    NonLeader,
    Pid(u32),
    Session(u32),
    RealUser(u32),
    EffectiveUser(u32),
    RealGroup(u32),
    Terminal(bool),
}

impl Selection {
    fn matches(self, row: &ProcessStatus) -> bool {
        match self {
            Self::All => true,
            Self::Console => row.console,
            Self::NonLeader => row.pid != row.sid,
            Self::Pid(id) => row.pid == id,
            Self::Session(id) => row.sid == id,
            Self::RealUser(id) => row.uid == id,
            Self::EffectiveUser(id) => row.euid == id,
            Self::RealGroup(id) => row.gid == id,
            Self::Terminal(console) => row.console == console,
        }
    }
}

#[derive(Clone, Copy)]
enum Field {
    Pid, Parent, Group, Session, Uid, Euid, RealUser, User, Nice, State, Tty, Elapsed, Cpu, CpuPercent, Command,
    Gid, Egid, RealGroup, EffectiveGroup, VirtualSize, Arguments, StartTime,
    Flags, Priority, Address, SizePages, Wait,
}

#[derive(Clone, Copy)]
struct Column<'a> {
    field: Field,
    heading: &'a [u8],
    width: usize,
}

impl<'a> Column<'a> {
    const fn new(field: Field, heading: &'a [u8]) -> Self {
        Self { field, heading, width: heading.len() }
    }

    const fn wide(field: Field, heading: &'a [u8], width: usize) -> Self {
        Self { field, heading, width }
    }
}

const DEFAULT: &[Column<'static>] = &[
    Column::new(Field::Pid, b"PID"),
    Column::new(Field::Tty, b"TTY"),
    Column::new(Field::Cpu, b"TIME"),
    Column::new(Field::Command, b"CMD"),
];

fn extended_listing(columns: &mut Vec<Column<'_>>, full: bool, long: bool, names: &Namelist<'_>) {
    if long {
        columns.extend([Column::wide(Field::Flags, b"F", 2), Column::new(Field::State, b"S")]);
    }
    columns.extend([
        Column::wide(if full { Field::User } else { Field::Euid }, b"UID", 10),
        Column::wide(Field::Pid, b"PID", 10),
        Column::wide(Field::Parent, b"PPID", 10),
        Column::wide(Field::CpuPercent, b"C", 3),
    ]);
    if long {
        columns.extend([
            Column::wide(Field::Priority, b"PRI", 3),
            Column::wide(Field::Nice, b"NI", 3),
            Column::new(Field::Address, b"ADDR"),
            Column::wide(Field::SizePages, b"SZ", 7),
            Column::wide(Field::Wait, b"WCHAN", names.width().max(b"WCHAN".len())),
        ]);
    }
    if full {
        columns.push(Column::wide(Field::StartTime, b"STIME", 24));
    }
    columns.extend([
        Column::new(Field::Tty, b"TTY"),
        Column::wide(Field::Cpu, b"TIME", 8),
        Column::new(if full { Field::Arguments } else { Field::Command }, b"CMD"),
    ]);
}

impl Field {
    fn select(name: &[u8]) -> Option<(Self, &'static [u8])> {
        Some(match name {
            b"pid" => (Self::Pid, b"PID"),
            b"ppid" => (Self::Parent, b"PPID"),
            b"pgid" => (Self::Group, b"PGID"),
            b"sid" => (Self::Session, b"SID"),
            b"uid" => (Self::Uid, b"UID"),
            b"euid" => (Self::Euid, b"EUID"),
            b"ruser" => (Self::RealUser, b"RUSER"),
            b"user" => (Self::User, b"USER"),
            b"gid" => (Self::Gid, b"GID"),
            b"egid" => (Self::Egid, b"EGID"),
            b"rgroup" => (Self::RealGroup, b"RGROUP"),
            b"group" => (Self::EffectiveGroup, b"GROUP"),
            b"nice" => (Self::Nice, b"NI"),
            b"state" | b"s" => (Self::State, b"S"),
            b"tty" => (Self::Tty, b"TT"),
            b"etime" => (Self::Elapsed, b"ELAPSED"),
            b"time" => (Self::Cpu, b"TIME"),
            b"pcpu" => (Self::CpuPercent, b"%CPU"),
            b"vsz" => (Self::VirtualSize, b"VSZ"),
            b"comm" => (Self::Command, b"COMMAND"),
            b"args" => (Self::Arguments, b"COMMAND"),
            _ => return None,
        })
    }
}

fn split(byte: &u8) -> bool {
    matches!(*byte, b' ' | b'\t' | b',')
}

fn format_columns<'a>(mut format: &'a [u8], columns: &mut Vec<Column<'a>>) -> Option<()> {
    let before = columns.len();
    while let Some(start) = format.iter().position(|byte| !split(byte)) {
        format = &format[start..];
        let end = format.iter().position(|byte| split(byte) || *byte == b'=').unwrap_or(format.len());
        let (field, heading) = Field::select(&format[..end])?;
        let tail = &format[end..];
        if let Some(heading) = tail.strip_prefix(b"=") {
            columns.push(Column::new(field, heading));
            break;
        }
        columns.push(Column::new(field, heading));
        format = tail;
    }
    (before != columns.len()).then_some(())
}

fn decimal(bytes: &[u8]) -> Option<u32> {
    if !bytes.first()?.is_ascii_digit() {
        return None;
    }
    core::str::from_utf8(bytes).ok()?.parse().ok()
}

fn select_list(flag: u8, values: &[u8], selections: &mut Vec<Selection>) -> Option<()> {
    let before = selections.len();
    for item in values.split(split).filter(|entry| !entry.is_empty()) {
        selections.push(match flag {
            b'p' => Selection::Pid(decimal(item)?),
            b'g' => Selection::Session(decimal(item)?),
            b'U' => Selection::RealUser(accounts::uid(item).or_else(|| decimal(item))?),
            b'u' => Selection::EffectiveUser(accounts::uid(item).or_else(|| decimal(item))?),
            b'G' => Selection::RealGroup(decimal(item)?),
            b't' => Selection::Terminal(match item {
                b"tty" | b"/dev/tty" => true,
                b"?" => false,
                _ => return None,
            }),
            _ => return None,
        });
    }
    (before != selections.len()).then_some(())
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    let mut columns = Vec::new();
    let mut selections = Vec::new();
    let mut full = false;
    let mut long = false;
    let mut namelist_path = None;
    while let Some(option) = args.next() {
        if option == b"--" && args.next().is_none() {
            break;
        }
        let Some(flags) = option.strip_prefix(b"-").filter(|flags| !flags.is_empty()) else {
            return usage();
        };
        for (index, &flag) in flags.iter().enumerate() {
            match flag {
                b'A' | b'e' => selections.push(Selection::All),
                b'a' => selections.push(Selection::Console),
                b'd' => selections.push(Selection::NonLeader),
                b'f' => full = true,
                b'l' => long = true,
                b'w' => (), // Default columns already fit within LINE_MAX.
                b'o' | b'p' | b'g' | b'G' | b'U' | b'u' | b't' | b'n' => {
                    let tail = &flags[index + 1..];
                    let value = if tail.is_empty() { args.next() } else { Some(tail) };
                    let parsed = value.and_then(|value| {
                        match flag {
                            b'o' => format_columns(value, &mut columns),
                            b'n' if !value.is_empty() => {
                                namelist_path = Some(value);
                                Some(())
                            }
                            b'n' => None,
                            _ => select_list(flag, value, &mut selections),
                        }
                    });
                    if parsed.is_none() {
                        return usage();
                    }
                    break;
                }
                _ => return usage(),
            }
        }
    }
    let listing = columns.is_empty();
    let full = full && listing;
    let long = long && listing;
    let mut names_storage;
    let names = if let Some(path) = namelist_path {
        names_storage = [0; namelist::MAX_BYTES];
        match read_bounded_file(path, &mut names_storage) {
            Ok(Some(length)) => match Namelist::parse(&names_storage[..length]) {
                Some(names) => names,
                None => return namelist_error(path, b"invalid namelist"),
            },
            Ok(None) => return namelist_error(path, b"namelist is too large"),
            Err(_) => return namelist_error(path, b"cannot read namelist"),
        }
    } else {
        Namelist::DEFAULT
    };
    if full || long {
        extended_listing(&mut columns, full, long, &names);
    }
    let columns = if columns.is_empty() { DEFAULT } else { &columns };
    let mut zone_data = Vec::new();
    let timezone = if full {
        let name = start.environment().find_map(|entry| entry.strip_prefix(b"TZ=")).unwrap_or_default();
        resolve_timezone(name, &mut zone_data).unwrap_or(TimeZone::UTC)
    } else {
        TimeZone::UTC
    };
    let mut records = [ProcessStatus::EMPTY; MAX_TASKS];
    let result = (|| {
        let count = if long {
            snapshot_long(&mut records)?
        } else if full {
            snapshot_with_start_time(&mut records)?
        } else if columns.iter().any(|column| matches!(column.field, Field::VirtualSize)) {
            snapshot_with_memory(&mut records)?
        } else {
            snapshot(&mut records)?
        };
        let records = &records[..count];
        let pid = getpid()?;
        let caller = records.iter().find(|row| row.pid == pid).ok_or(dcpu32_user::ESRCH)?;
        render(records, caller, columns, &selections, listing, &timezone, &names)
    })();
    match result {
        Ok(found) => i32::from(!found),
        Err(_) => {
            diagnostic(b"ps", b"", b"cannot read or write process status");
            1
        }
    }
}

fn usage() -> i32 {
    diagnostic(b"ps", b"", b"usage: ps [-aAdeflw] [-p PIDs] [-g SIDs] [-G GIDs] [-U users] [-u users] [-t terminals] [-n namelist] [-o format]...");
    2
}

fn namelist_error(path: &[u8], message: &[u8]) -> i32 {
    diagnostic(b"ps", path, message);
    1
}

fn render(
    records: &[ProcessStatus], caller: &ProcessStatus, columns: &[Column<'_>],
    selections: &[Selection], listing: bool, timezone: &TimeZone<'_>, names: &Namelist<'_>,
) -> Result<bool, u32> {
    let mut line = Vec::new();
    if columns.iter().any(|column| !column.heading.is_empty()) {
        for (index, column) in columns.iter().enumerate() {
            if index != 0 { line.push(b' '); }
            let start = line.len();
            line.extend_from_slice(column.heading);
            if index + 1 < columns.len() {
                line.resize(start + column.width, b' ');
            }
        }
        line.push(b'\n');
        write_all(1, &line)?;
    }
    let mut duration = String::new();
    let show_arguments = columns.iter().any(|column| matches!(column.field, Field::Arguments));
    let mut argv = [0; ARGUMENT_BYTES];
    let mut found = false;
    for row in records {
        let selected = if selections.is_empty() {
            row.euid == caller.euid && row.console == caller.console
        } else {
            selections.iter().any(|selection| selection.matches(row))
        };
        if !selected {
            continue;
        }
        found = true;
        line.clear();
        let arguments = if show_arguments && row.state != b'Z' {
            match arguments(row.pid, &mut argv) {
                Ok(length) => &argv[..length],
                Err(dcpu32_user::ESRCH) => &[],
                Err(errno) => return Err(errno),
            }
        } else {
            &[]
        };
        for (index, column) in columns.iter().enumerate() {
            if index != 0 { line.push(b' '); }
            let start = line.len();
            if listing && row.state == b'Z' && matches!(column.field, Field::Command | Field::Arguments) {
                line.extend_from_slice(b"<defunct>");
            } else {
                cell(row, column.field, arguments, timezone, names, &mut line, &mut duration);
            }
            if index + 1 < columns.len() && line.len() - start < column.width {
                line.resize(start + column.width, b' ');
            }
        }
        line.push(b'\n');
        write_all(1, &line)?;
    }
    Ok(found)
}

fn printable(byte: u8) -> u8 {
    if (b' '..=b'~').contains(&byte) { byte } else { b'?' }
}

fn command(row: &ProcessStatus, output: &mut Vec<u8>) {
    let length = row.command.iter().position(|&byte| byte == 0).unwrap_or(row.command.len());
    if length == 0 {
        output.push(b'?');
    } else {
        output.extend(row.command[..length].iter().copied().map(printable));
    }
}

fn cell(
    row: &ProcessStatus, field: Field, argv: &[u8], timezone: &TimeZone<'_>, names: &Namelist<'_>,
    output: &mut Vec<u8>, time_text: &mut String,
) {
    let n = match field {
        Field::Pid => row.pid,
        Field::Parent => row.parent,
        Field::Group => row.pgid,
        Field::Session => row.sid,
        Field::Uid => row.uid,
        Field::Euid => row.euid,
        Field::Gid => row.gid,
        Field::Egid => row.egid,
        Field::VirtualSize => row.virtual_kib.expect("vsz requested a memory snapshot"),
        Field::SizePages => row.virtual_kib.expect("long snapshot size") / (PAGE_SIZE / 1024),
        Field::Priority => (row.nice + NZERO) as u32,
        Field::Address => { output.push(b'-'); return; }
        Field::Flags => {
            time_text.clear();
            write!(time_text, "{:o}", row.detail.expect("long snapshot flags").flags).unwrap();
            output.extend_from_slice(time_text.as_bytes());
            return;
        }
        Field::Wait => {
            let wait = row.detail.expect("long snapshot wait channel").wait;
            output.extend_from_slice(names.label(wait));
            return;
        }
        Field::RealUser | Field::User | Field::RealGroup | Field::EffectiveGroup => {
            let mut name = [0; 255];
            let (id, length) = match field {
                Field::RealUser => (row.uid, accounts::user_name(row.uid, &mut name)),
                Field::User => (row.euid, accounts::user_name(row.euid, &mut name)),
                Field::RealGroup => (row.gid, accounts::group_name(row.gid, &mut name)),
                Field::EffectiveGroup => (row.egid, accounts::group_name(row.egid, &mut name)),
                _ => unreachable!(),
            };
            if let Some(length) = length {
                if length != 0 && name[..length].iter().all(|byte| byte.is_ascii_graphic()) {
                    output.extend_from_slice(&name[..length]);
                    return;
                }
            }
            id
        }
        Field::CpuPercent => {
            let percent = row.cpu_us.saturating_mul(100).checked_div(row.elapsed_us).unwrap_or(0);
            output.extend_from_slice(number(percent, &mut [0; 20]));
            return;
        }
        Field::State => { output.push(row.state); return; }
        Field::Tty => { output.extend_from_slice(if row.console { b"tty" } else { b"?" }); return; }
        Field::Nice => {
            if row.nice < 0 { output.push(b'-'); }
            row.nice.unsigned_abs()
        }
        Field::Command => {
            command(row, output);
            return;
        }
        Field::Arguments => {
            if argv.is_empty() {
                output.push(b'[');
                command(row, output);
                output.push(b']');
            } else {
                let argv = argv.strip_suffix(&[0]).unwrap_or(argv);
                output.extend(argv.iter().map(|&byte| if byte == 0 { b' ' } else { printable(byte) }));
            }
            return;
        }
        Field::StartTime => {
            let seconds = (row.started_realtime_us.expect("full snapshot start time") / 1_000_000) as i64;
            let local = LocalTime::from_zone(seconds, timezone);
            if let Some(local) = local {
                time_text.clear();
                calendar_format::format(time_text, "%Y-%m-%dT%H:%M:%S%z", &local).unwrap();
                output.extend_from_slice(time_text.as_bytes());
            } else {
                output.push(b'-');
            }
            return;
        }
        Field::Elapsed | Field::Cpu => {
            let seconds = if matches!(field, Field::Elapsed) { row.elapsed_us } else { row.cpu_us } / 1_000_000;
            time_text.clear();
            let days = seconds / 86_400;
            let hours = seconds / 3_600 % 24;
            if days != 0 { write!(time_text, "{days}-").unwrap(); }
            if matches!(field, Field::Cpu) || hours != 0 || days != 0 {
                write!(time_text, "{hours:02}:").unwrap();
            }
            write!(time_text, "{:02}:{:02}", seconds / 60 % 60, seconds % 60).unwrap();
            output.extend_from_slice(time_text.as_bytes());
            return;
        }
    };
    output.extend_from_slice(number(n.into(), &mut [0; 20]));
}
