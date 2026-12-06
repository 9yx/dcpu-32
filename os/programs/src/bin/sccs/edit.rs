//! POSIX adapter for SCCS checkout identity and auxiliary files.
use alloc::vec::Vec;
use dcpu32_programs::{calendar::LocalTime, io::number, startup::Startup};
use dcpu32_user::{
    accounts::getpwuid, calendar::format::{self, CalendarField, CalendarFields},
    getpid, getuid, stat::Stat, time::{clock_gettime, CLOCK_REALTIME}, unlink,
};

use super::{history, joined, pending, publish_file, snapshot, split_path, Error};

pub(super) fn identity() -> Result<Vec<u8>, Error> {
    let uid = getuid().map_err(|_| b"cannot read user ID".as_slice())?;
    let mut account = [0; 1024];
    let name = getpwuid(uid, &mut account).ok().flatten().map(|user| user.name.to_bytes());
    let mut uid_bytes = [0; 20];
    Ok(name.filter(|name| !name.is_empty() && !name.iter().any(u8::is_ascii_whitespace))
        .unwrap_or_else(|| number(u64::from(uid), &mut uid_bytes)).to_vec())
}

pub(super) fn timestamp(start: &Startup<'_>) -> Result<Vec<u8>, Error> {
    let now = clock_gettime(CLOCK_REALTIME).map_err(|_| b"cannot read guest clock".as_slice())?;
    let timezone = start.environment_value(c"TZ").map_or(b"".as_slice(), |value| value.to_bytes());
    let local = LocalTime::new(now.tv_sec, timezone).ok_or(b"invalid SCCS timestamp".as_slice())?;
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
    publish_file(&lock, &pid.to_ne_bytes(), None, 0o444)
        .map_err(|_| b"cannot acquire SCCS history lock".as_slice())?;
    let result = action();
    let released = unlink(&lock).map_err(|_| b"cannot remove SCCS history lock".as_slice());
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
    for (flag, list) in [(b" -i", selection.include), (b" -x", selection.exclude)] {
        if let Some(list) = list {
            line.extend_from_slice(flag);
            line.extend_from_slice(list);
        }
    }
    line.push(b'\n');
    pending::replace(path, original, &line)?;
    if let Err(error) = output() {
        let (updated, actual) = snapshot(path)?;
        if actual != line { return Err(b"SCCS checkout reservations changed before rollback"); }
        pending::replace(path, Some(updated), reservations)
            .map_err(|_| b"cannot roll back failed SCCS checkout".as_slice())?;
        return Err(error);
    }
    Ok(())
}

pub(super) fn auxiliary(path: &[u8], tag: &[u8]) -> Result<Vec<u8>, Error> {
    let (parent, name) = split_path(path);
    let name = name.strip_prefix(b"s.").ok_or(b"invalid SCCS history filename".as_slice())?;
    let mut path = joined(parent, tag);
    path.extend_from_slice(name);
    Ok(path)
}
