use crate::io::{diagnostic, number, write_all};
use dcpu32_user::resource::{
    getrlimit, setrlimit, Rlimit, RLIMIT_AS, RLIMIT_CPU, RLIMIT_FSIZE, RLIMIT_NOFILE, RLIM_INFINITY,
};

const NAME: &[u8] = b"ulimit";

struct Resource {
    option: u8,
    id: i32,
    scale: u32,
    label: &'static [u8],
}

const RESOURCES: [Resource; 4] = [
    Resource { option: b'f', id: RLIMIT_FSIZE, scale: 512, label: b"file size (512-byte blocks)" },
    Resource { option: b'n', id: RLIMIT_NOFILE, scale: 1, label: b"open files" },
    Resource { option: b't', id: RLIMIT_CPU, scale: 1, label: b"CPU time (seconds)" },
    Resource { option: b'v', id: RLIMIT_AS, scale: 1024, label: b"address space (KiB)" },
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Soft,
    Hard,
}

pub(super) fn run<'a>(mut args: impl Iterator<Item = &'a [u8]>) -> u8 {
    let mut side = None;
    let mut resource = None;
    let mut all = false;
    let mut operand = args.next();
    while let Some(option) = operand {
        if option == b"--" {
            operand = args.next();
            break;
        }
        let Some(flags) = option.strip_prefix(b"-").filter(|flags| !flags.is_empty()) else {
            break;
        };
        for &flag in flags {
            match flag {
                b'S' | b'H' => {
                    let selected = if flag == b'S' { Side::Soft } else { Side::Hard };
                    if side.is_some_and(|side| side != selected) {
                        return usage();
                    }
                    side = Some(selected);
                }
                b'a' if resource.is_none() => all = true,
                option if !all && resource.is_none() => {
                    resource = RESOURCES.iter().find(|resource| resource.option == option);
                    if resource.is_none() {
                        return usage();
                    }
                }
                _ => return usage(),
            }
        }
        operand = args.next();
    }
    if args.next().is_some() || (all && operand.is_some()) {
        return usage();
    }

    let resource = resource.unwrap_or(&RESOURCES[0]);
    let result = if let Some(operand) = operand {
        let Some(value) = limit_value(operand, resource.scale) else {
            diagnostic(NAME, operand, b"invalid limit");
            return 2;
        };
        change(resource, side, value)
    } else if all {
        RESOURCES.iter().try_for_each(|resource| report(resource, side, true))
    } else {
        report(resource, side, false)
    };
    if result.is_err() {
        diagnostic(NAME, b"", b"cannot access or change resource limit");
        return 1;
    }
    0
}

fn usage() -> u8 {
    diagnostic(NAME, b"", b"usage: ulimit [-H|-S] [-f|-n|-t|-v] [limit] or ulimit [-H|-S] -a");
    2
}

fn limit_value(operand: &[u8], scale: u32) -> Option<u32> {
    if operand == b"unlimited" {
        return Some(RLIM_INFINITY);
    }
    let value = core::str::from_utf8(operand).ok()?.parse::<u32>().ok()?.checked_mul(scale)?;
    (value != RLIM_INFINITY).then_some(value)
}

fn change(resource: &Resource, side: Option<Side>, value: u32) -> Result<(), u32> {
    let mut limit = match side {
        None => Rlimit { rlim_cur: value, rlim_max: value },
        Some(_) => getrlimit(resource.id)?,
    };
    match side {
        Some(Side::Soft) => limit.rlim_cur = value,
        Some(Side::Hard) => limit.rlim_max = value,
        None => (),
    }
    setrlimit(resource.id, limit)
}

fn report(resource: &Resource, side: Option<Side>, all: bool) -> Result<(), u32> {
    let limit = getrlimit(resource.id)?;
    let value = if side == Some(Side::Hard) { limit.rlim_max } else { limit.rlim_cur };
    if all {
        write_all(1, resource.label)?;
        write_all(1, &[b' ', b'(', b'-', resource.option, b')', b' '])?;
    }
    if value == RLIM_INFINITY {
        write_all(1, b"unlimited\n")
    } else {
        write_all(1, number(u64::from(value / resource.scale), &mut [0; 20]))?;
        write_all(1, b"\n")
    }
}
