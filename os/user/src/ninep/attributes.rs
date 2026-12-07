//! Translation between dot-L attributes and the POSIX metadata representation.

use super::wire::{Qid, Reader, Writer, EPROTO};
use crate::{
    credentials::FileAccess,
    stat::{Stat, TimeUpdate, Timespec},
    EINVAL, ENOTSUP, EOVERFLOW,
};

pub(super) const NLINK: u64 = 0x02;
pub(super) const BTIME: u64 = 0x800;
pub(super) const BASIC: u64 = 0x7ff;
// P9_STATS_MODE, P9_STATS_UID, P9_STATS_GID and P9_STATS_INO.
pub(super) const ACCESS: u64 = 0x10d;
pub(super) const SIZE: usize = 153;

pub(super) fn encode(out: &mut [u8], mask: u64, qid: Qid, stat: Stat, birth: Option<Timespec>) -> Option<usize> {
    let mut body = Writer::new(out.get_mut(..SIZE)?);
    let birth = birth.filter(|_| mask & BTIME != 0);
    body.u64((mask & BASIC) | if birth.is_some() { BTIME } else { 0 })?;
    qid.encode(body.reserve(Qid::SIZE)?);
    for value in [stat.st_mode, stat.st_uid, stat.st_gid] {
        body.u32(value)?;
    }
    for value in [
        u64::from(stat.st_nlink),
        u64::from(stat.st_rdev),
        stat.st_size as u64,
        stat.st_blksize as u64,
        stat.st_blocks as u64,
    ] {
        body.u64(value)?;
    }
    for time in [stat.st_atim, stat.st_mtim, stat.st_ctim] {
        body.u64(time.tv_sec as u64)?;
        body.u64(time.tv_nsec as u64)?;
    }
    let birth = birth.unwrap_or_default();
    body.u64(birth.tv_sec as u64)?;
    body.u64(birth.tv_nsec as u64)?;
    body.reserve(2 * 8)?.fill(0); // generation and data version
    Some(body.len())
}

fn decode_prefix(body: &mut Reader<'_>, requested: u64) -> Result<(Qid, FileAccess, u64), u32> {
    let valid = body.u64().ok_or(EPROTO)?;
    if valid & requested != requested {
        return Err(EPROTO);
    }
    let qid = Qid::decode(body).ok_or(EPROTO)?;
    let access = FileAccess {
        mode: body.u32().ok_or(EPROTO)?,
        uid: body.u32().ok_or(EPROTO)?,
        gid: body.u32().ok_or(EPROTO)?,
    };
    Ok((qid, access, valid))
}

pub(super) fn decode_access(mut body: Reader<'_>) -> Result<(Qid, FileAccess), u32> {
    let (qid, access, _) = decode_prefix(&mut body, ACCESS)?;
    // Rgetattr has a fixed layout, even when only some fields are valid.
    if body.take(SIZE - (8 + Qid::SIZE + 3 * 4)).is_none() || !body.done() {
        return Err(EPROTO);
    }
    Ok((qid, access))
}

pub(super) fn decode(body: Reader<'_>, device: u32) -> Result<(Qid, Stat), u32> {
    decode_extended(body, device).map(|(qid, stat, _)| (qid, stat))
}

pub(super) fn decode_extended(mut body: Reader<'_>, device: u32) -> Result<(Qid, Stat, Option<Timespec>), u32> {
    let (qid, access, valid) = decode_prefix(&mut body, BASIC)?;
    let mut stat = Stat::device(device, qid.path, access.mode);
    stat.st_uid = access.uid;
    stat.st_gid = access.gid;
    stat.st_nlink = body
        .u64()
        .ok_or(EPROTO)?
        .try_into()
        .map_err(|_| EOVERFLOW)?;
    stat.st_rdev = body
        .u64()
        .ok_or(EPROTO)?
        .try_into()
        .map_err(|_| EOVERFLOW)?;
    stat.st_size = body
        .u64()
        .ok_or(EPROTO)?
        .try_into()
        .map_err(|_| EOVERFLOW)?;
    stat.st_blksize = body
        .u64()
        .ok_or(EPROTO)?
        .try_into()
        .map_err(|_| EOVERFLOW)?;
    stat.st_blocks = body
        .u64()
        .ok_or(EPROTO)?
        .try_into()
        .map_err(|_| EOVERFLOW)?;
    for time in [&mut stat.st_atim, &mut stat.st_mtim, &mut stat.st_ctim] {
        let seconds = body.u64().ok_or(EPROTO)? as i64;
        let nanoseconds = body.u64().ok_or(EPROTO)?;
        if nanoseconds >= 1_000_000_000 {
            return Err(EPROTO);
        }
        *time = Timespec::seconds(seconds);
        time.tv_nsec = nanoseconds as i32;
    }
    let seconds = body.u64().ok_or(EPROTO)? as i64;
    let nanos = body.u64().ok_or(EPROTO)?;
    let birth = if valid & BTIME != 0 {
        if nanos >= 1_000_000_000 { return Err(EPROTO); }
        Some(Timespec::new(seconds, nanos as i32))
    } else { None };
    if body.take(2 * 8).is_none() || !body.done() {
        return Err(EPROTO);
    }
    Ok((qid, stat, birth))
}

const SET_MODE: u32 = 1;
const SET_UID: u32 = 2;
const SET_GID: u32 = 4;
const SET_SIZE: u32 = 8;
const SET_ATIME: u32 = 0x10;
const SET_MTIME: u32 = 0x20;
const SET_CTIME: u32 = 0x40;
const SET_ATIME_VALUE: u32 = 0x80;
const SET_MTIME_VALUE: u32 = 0x100;

/// Metadata changes requested in one 9P2000.L Tsetattr message.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SetAttributes {
    pub mode: Option<u32>,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub size: Option<u64>,
    /// Access and modification time, in wire order.
    pub times: [TimeUpdate; 2],
    pub ctime: bool,
}

impl SetAttributes {
    pub(super) fn truncate(size: u64) -> Self {
        Self {
            size: Some(size),
            times: [TimeUpdate::Omit, TimeUpdate::Now],
            ctime: true,
            ..Self::default()
        }
    }

    pub(super) fn device_mode(self) -> Result<u32, u32> {
        let mode = self.mode.ok_or(crate::EROFS)?;
        if self != (Self { mode: Some(mode), ctime: self.ctime, ..Self::default() }) {
            return Err(crate::EROFS);
        }
        Ok(mode & 0o7777)
    }

    /// A mounted FIFO uses this request after completing a read in the POSIX service.
    pub(super) fn access_now() -> Self {
        Self { times: [TimeUpdate::Now, TimeUpdate::Omit], ..Self::default() }
    }

    pub(super) fn encode(self, body: &mut Writer<'_>) -> Option<()> {
        let [atime, mtime] = self.times;
        let mut valid = time_mask(atime, SET_ATIME, SET_ATIME_VALUE)
            | time_mask(mtime, SET_MTIME, SET_MTIME_VALUE);
        for (changed, mask) in [
            (self.mode.is_some(), SET_MODE),
            (self.uid.is_some(), SET_UID),
            (self.gid.is_some(), SET_GID),
            (self.size.is_some(), SET_SIZE),
            (self.ctime, SET_CTIME),
        ] {
            if changed {
                valid |= mask;
            }
        }
        body.u32(valid)?;
        body.u32(self.mode.unwrap_or(0))?;
        body.u32(self.uid.unwrap_or(0))?;
        body.u32(self.gid.unwrap_or(0))?;
        body.u64(self.size.unwrap_or(0))?;
        for update in self.times {
            let time = update.resolve(Timespec::new(0, 0)).unwrap_or_default();
            body.u64(time.tv_sec as u64)?;
            body.u64(time.tv_nsec as u64)?;
        }
        Some(())
    }

    pub(super) fn decode(mut body: Reader<'_>) -> Result<Self, u32> {
        let valid = body.u32().ok_or(EINVAL)?;
        let mode = body.u32().ok_or(EINVAL)?;
        let uid = body.u32().ok_or(EINVAL)?;
        let gid = body.u32().ok_or(EINVAL)?;
        let size = body.u64().ok_or(EINVAL)?;
        let atime = decode_time(&mut body, valid, SET_ATIME, SET_ATIME_VALUE)?;
        let mtime = decode_time(&mut body, valid, SET_MTIME, SET_MTIME_VALUE)?;
        if !body.done() {
            return Err(EINVAL);
        }
        let supported = SET_MODE | SET_UID | SET_GID | SET_SIZE | SET_ATIME | SET_MTIME
            | SET_CTIME | SET_ATIME_VALUE | SET_MTIME_VALUE;
        if valid & !supported != 0 {
            return Err(ENOTSUP);
        }
        Ok(Self {
            mode: (valid & SET_MODE != 0).then_some(mode),
            uid: (valid & SET_UID != 0).then_some(uid),
            gid: (valid & SET_GID != 0).then_some(gid),
            size: (valid & SET_SIZE != 0).then_some(size),
            times: [atime, mtime],
            ctime: valid & SET_CTIME != 0,
        })
    }
}

fn time_mask(update: TimeUpdate, time: u32, explicit: u32) -> u32 {
    match update {
        TimeUpdate::Omit => 0,
        TimeUpdate::Now => time,
        TimeUpdate::Explicit(_) => time | explicit,
    }
}

fn decode_time(body: &mut Reader<'_>, valid: u32, time: u32, explicit: u32) -> Result<TimeUpdate, u32> {
    let seconds = body.u64().ok_or(EINVAL)? as i64;
    let nanoseconds = body.u64().ok_or(EINVAL)?;
    match (valid & time != 0, valid & explicit != 0) {
        (false, false) => Ok(TimeUpdate::Omit),
        (true, false) => Ok(TimeUpdate::Now),
        (true, true) if nanoseconds < 1_000_000_000 => {
            Ok(TimeUpdate::Explicit(Timespec::new(seconds, nanoseconds as i32)))
        }
        _ => Err(EINVAL),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn birth_time_round_trips_only_when_available_and_requested() {
        let qid = Qid { kind: 0, version: 0, path: 42 };
        let stat = Stat::device(4, 42, crate::stat::S_IFREG | 0o600);
        let birth = Some(Timespec::new(0, 0));
        for (requested, supplied, expected) in [(BASIC, birth, None), (BASIC | BTIME, birth, birth), (BASIC | BTIME, None, None)] {
            let mut wire = [0; SIZE];
            assert_eq!(encode(&mut wire, requested, qid, stat, supplied), Some(SIZE));
            assert_eq!(decode_extended(Reader::new(&wire), 4).unwrap().2, expected);
        }
    }

    #[test]
    fn access_reply_does_not_convert_file_size() {
        let qid = Qid { kind: 0, version: 3, path: 0x1234_5678_9abc_def0 };
        let mut stat = Stat::device(42, qid.path, crate::stat::S_IFREG | 0o640);
        stat.st_uid = 1000;
        stat.st_gid = 100;
        let mut bytes = [0; SIZE];
        assert_eq!(encode(&mut bytes, BASIC, qid, stat, None), Some(SIZE));
        // The wire size is unsigned. Set its high bit without changing the identity.
        let file_size = 8 + Qid::SIZE + 3 * 4 + 2 * 8;
        bytes[file_size..file_size + 8].copy_from_slice(&(1u64 << 63).to_le_bytes());
        assert_eq!(decode(Reader::new(&bytes), 42), Err(EOVERFLOW));
        let (actual, access) = decode_access(Reader::new(&bytes)).unwrap();
        assert_eq!(actual, qid);
        assert_eq!((access.mode, access.uid, access.gid), (stat.st_mode, stat.st_uid, stat.st_gid));
    }

    #[test]
    fn access_reply_requires_requested_fields_and_exact_length() {
        let qid = Qid { kind: 0, version: 0, path: 12 };
        let stat = Stat::device(42, qid.path, crate::stat::S_IFREG | 0o644);
        let mut bytes = [0; SIZE + 1];
        assert_eq!(encode(&mut bytes, ACCESS, qid, stat, None), Some(SIZE));
        assert!(decode_access(Reader::new(&bytes[..SIZE])).is_ok());
        assert!(matches!(decode_access(Reader::new(&bytes[..SIZE - 1])), Err(EPROTO)));
        assert!(matches!(decode_access(Reader::new(&bytes)), Err(EPROTO)));
        bytes[..8].copy_from_slice(&(ACCESS & !0x100).to_le_bytes());
        assert!(matches!(decode_access(Reader::new(&bytes[..SIZE])), Err(EPROTO)));
    }

    #[test]
    fn setattr_time_flags_match_dot_l() {
        let mut bytes = [0; 56];
        let atime = Timespec::new(-123, 456_789_123);
        let update = SetAttributes {
            times: [TimeUpdate::Explicit(atime), TimeUpdate::Now],
            ctime: true,
            ..SetAttributes::default()
        };
        assert_eq!(update.encode(&mut Writer::new(&mut bytes)), Some(()));
        assert_eq!(&bytes[..4], &0xf0u32.to_le_bytes());
        assert_eq!(&bytes[24..32], &(-123i64).to_le_bytes());
        assert_eq!(&bytes[32..40], &456_789_123u64.to_le_bytes());
        assert_eq!(SetAttributes::decode(Reader::new(&bytes)), Ok(update));

        // A server ignores the pair of integers for a non-explicit field.
        bytes[40..].fill(0xff);
        assert_eq!(SetAttributes::decode(Reader::new(&bytes)), Ok(update));
        bytes[..4].copy_from_slice(&0x80u32.to_le_bytes());
        assert_eq!(SetAttributes::decode(Reader::new(&bytes)), Err(EINVAL));
    }

    #[test]
    fn setattr_mask_distinguishes_zero_from_unchanged() {
        let mut bytes = [0; 56];
        let update = SetAttributes { mode: Some(0o640), size: Some(0), ..SetAttributes::default() };
        assert_eq!(update.encode(&mut Writer::new(&mut bytes)), Some(()));
        assert_eq!(bytes[..8], [9, 0, 0, 0, 0xa0, 1, 0, 0]);
        assert_eq!(SetAttributes::decode(Reader::new(&bytes)), Ok(update));
        bytes[1] |= 0x02;
        assert_eq!(SetAttributes::decode(Reader::new(&bytes)), Err(ENOTSUP));
        assert_eq!(SetAttributes::decode(Reader::new(&bytes[..55])), Err(EINVAL));
    }
}
