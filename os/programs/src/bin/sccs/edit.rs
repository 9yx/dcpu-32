//! POSIX adapter for SCCS checkout identity and auxiliary files.
use alloc::vec::Vec;
use dcpu32_programs::{calendar::{LocalTime, resolve_timezone}, io::number, startup::Startup};
use dcpu32_user::{
    accounts::getpwuid, calendar::format::{self, CalendarField, CalendarFields},
    PATH_MAX, getcwd, getpid, getuid, realpath, stat::Stat, time::{clock_gettime, CLOCK_REALTIME}, unlink,
};

use super::{history, interrupt, joined, pending, publish_file, split_path, Error};

pub(super) fn identity() -> Result<Vec<u8>, Error> {
    let uid = getuid().map_err(|_| b"cannot read user ID".as_slice())?;
    let mut account = [0; 1024];
    let name = getpwuid(uid, &mut account).ok().flatten().map(|user| user.name.to_bytes());
    let mut uid_bytes = [0; 20];
    Ok(name.filter(|name| !name.is_empty() && !name.iter().any(u8::is_ascii_whitespace))
        .unwrap_or_else(|| number(u64::from(uid), &mut uid_bytes)).to_vec())
}

fn local_time<'a>(
    start: &Startup<'a>, seconds: Option<i64>, storage: &'a mut Vec<u8>,
) -> Result<LocalTime<'a>, Error> {
    let seconds = match seconds {
        Some(seconds) => seconds,
        None => clock_gettime(CLOCK_REALTIME).map_err(|_| b"cannot read guest clock".as_slice())?.tv_sec,
    };
    let timezone = start.environment_value(c"TZ").map_or(b"".as_slice(), |value| value.to_bytes());
    resolve_timezone(timezone, storage)
        .and_then(|zone| LocalTime::from_zone(seconds, &zone))
        .ok_or(b"invalid SCCS timestamp".as_slice())
}

pub(super) fn keyword_time(start: &Startup<'_>, seconds: Option<i64>) -> Result<history::report::Date, Error> {
    use CalendarField::{Day, Hour, Minute, Month, Second, Year};
    let mut storage = Vec::new();
    let local = local_time(start, seconds, &mut storage)?;
    let fields = [Year, Month, Day, Hour, Minute, Second].map(|field| local.get(field).rem_euclid(100) as u32);
    Ok(history::report::Date::from_clock_fields(fields))
}

pub(super) fn keyword_path(path: &[u8]) -> Result<Vec<u8>, Error> {
    let (parent, name) = split_path(path);
    let mut buffer = [0; PATH_MAX];
    let directory = if parent.is_empty() { getcwd(&mut buffer) } else { realpath(parent, &mut buffer) }
        .map_err(|_| b"cannot resolve SCCS history directory".as_slice())?;
    let mut absolute = directory.to_vec();
    if !absolute.ends_with(b"/") { absolute.push(b'/'); }
    absolute.extend_from_slice(name);
    Ok(absolute)
}

pub(super) fn timestamp(start: &Startup<'_>) -> Result<Vec<u8>, Error> {
    let mut storage = Vec::new();
    let local = local_time(start, None, &mut storage)?;
    let pattern = if (1969..=2068).contains(&local.get(CalendarField::Year)) {
        b"%y/%m/%d %H:%M:%S".as_slice()
    } else {
        b"%Y/%m/%d %H:%M:%S"
    };
    let mut timestamp = Vec::new();
    format::format(&mut |bytes: &[u8]| { timestamp.extend_from_slice(bytes); Ok(()) }, pattern, &local)
        .map_err(|_| b"cannot format SCCS timestamp".as_slice())?;
    Ok(timestamp)
}

pub(super) fn locked<T>(path: &[u8], action: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    let lock = auxiliary(path, b"z.")?;
    let pid = getpid().map_err(|_| b"cannot read process ID".as_slice())?;
    interrupt::protected(|| {
        interrupt::check()?;
        publish_file(&lock, &pid.to_ne_bytes(), None, 0o444)
            .map_err(|_| b"cannot acquire SCCS history lock".as_slice())
    })?;
    let result = interrupt::check().and_then(|()| action());
    let released = interrupt::protected(|| unlink(&lock).map_err(|_| b"cannot remove SCCS history lock".as_slice()));
    result.and_then(|value| released.map(|()| value))
}

pub(super) fn reserve(
    path: &[u8], original: Option<Stat>, reservations: &[u8],
    revision: &history::Revision<'_>, selection: &history::Selection<'_>,
    author: &[u8], timestamp: &[u8], output: impl FnOnce() -> Result<(), Error>,
) -> Result<(), Error> {
    let mut line = reservations.to_vec();
    let next = revision.next.as_deref().ok_or(b"missing next SCCS revision".as_slice())?;
    for field in [revision.id, next, author] {
        line.extend_from_slice(field);
        line.push(b' ');
    }
    line.extend_from_slice(timestamp);
    let (include, exclude) = revision.adjusted_lists.as_ref().map_or(
        (selection.include, selection.exclude),
        |(include, exclude)| (
            (!include.is_empty()).then_some(include.as_slice()),
            (!exclude.is_empty()).then_some(exclude.as_slice()),
        ),
    );
    for (flag, list) in [(b" -i", include), (b" -x", exclude)] {
        if let Some(list) = list {
            line.extend_from_slice(flag);
            line.extend_from_slice(list);
        }
    }
    line.push(b'\n');
    pending::replace_then(path, original, reservations, &line, output)
}

pub(super) fn auxiliary(path: &[u8], tag: &[u8]) -> Result<Vec<u8>, Error> {
    let (parent, name) = split_path(path);
    let name = name.strip_prefix(b"s.").ok_or(b"invalid SCCS history filename".as_slice())?;
    let mut path = joined(parent, tag);
    path.extend_from_slice(name);
    Ok(path)
}
