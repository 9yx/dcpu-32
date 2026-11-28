//! Translation between dot-L attributes and the POSIX metadata representation.

use super::wire::{Qid, Reader, Writer, EPROTO};
use crate::{
    stat::{Stat, Timespec},
    EINVAL, ENOTSUP, EOVERFLOW,
};

pub(super) const BASIC: u64 = 0x7ff;
pub(super) const SIZE: usize = 153;

pub(super) fn encode(out: &mut [u8], mask: u64, qid: Qid, stat: Stat) -> Option<usize> {
    let mut body = Writer::new(out.get_mut(..SIZE)?);
    body.u64(mask & BASIC)?;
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
    // birth time, generation and data version are not reported by ustar.
    body.reserve(4 * 8)?.fill(0);
    Some(body.len())
}

pub(super) fn decode(mut body: Reader<'_>, device: u32) -> Result<(Qid, Stat), u32> {
    let valid = body.u64().ok_or(EPROTO)?;
    if valid & BASIC != BASIC {
        return Err(EPROTO);
    }
    let qid = Qid::decode(&mut body).ok_or(EPROTO)?;
    let mode = body.u32().ok_or(EPROTO)?;
    let mut stat = Stat::device(device, qid.path, mode);
    stat.st_uid = body.u32().ok_or(EPROTO)?;
    stat.st_gid = body.u32().ok_or(EPROTO)?;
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
    if body.take(4 * 8).is_none() || !body.done() {
        return Err(EPROTO);
    }
    Ok((qid, stat))
}

const SET_MODE: u32 = 1;
const SET_UID: u32 = 2;
const SET_GID: u32 = 4;
const SET_SIZE: u32 = 8;

/// Metadata changes requested in one 9P2000.L Tsetattr message.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SetAttributes {
    pub mode: Option<u32>,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub size: Option<u64>,
}

impl SetAttributes {
    pub(super) fn encode(self, body: &mut Writer<'_>) -> Option<()> {
        let mut valid = 0;
        for (changed, mask) in [
            (self.mode.is_some(), SET_MODE),
            (self.uid.is_some(), SET_UID),
            (self.gid.is_some(), SET_GID),
            (self.size.is_some(), SET_SIZE),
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
        body.reserve(4 * 8)?.fill(0);
        Some(())
    }

    pub(super) fn decode(mut body: Reader<'_>) -> Result<Self, u32> {
        let valid = body.u32().ok_or(EINVAL)?;
        let mode = body.u32().ok_or(EINVAL)?;
        let uid = body.u32().ok_or(EINVAL)?;
        let gid = body.u32().ok_or(EINVAL)?;
        let size = body.u64().ok_or(EINVAL)?;
        body.take(4 * 8).ok_or(EINVAL)?;
        if !body.done() {
            return Err(EINVAL);
        }
        if valid & !(SET_MODE | SET_UID | SET_GID | SET_SIZE) != 0 {
            return Err(ENOTSUP);
        }
        Ok(Self {
            mode: (valid & SET_MODE != 0).then_some(mode),
            uid: (valid & SET_UID != 0).then_some(uid),
            gid: (valid & SET_GID != 0).then_some(gid),
            size: (valid & SET_SIZE != 0).then_some(size),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setattr_mask_distinguishes_zero_from_unchanged() {
        let mut bytes = [0; 56];
        let update = SetAttributes { mode: Some(0o640), size: Some(0), ..SetAttributes::default() };
        assert_eq!(update.encode(&mut Writer::new(&mut bytes)), Some(()));
        assert_eq!(bytes[..8], [9, 0, 0, 0, 0xa0, 1, 0, 0]);
        assert_eq!(SetAttributes::decode(Reader::new(&bytes)), Ok(update));
        bytes[0] |= 0x10;
        assert_eq!(SetAttributes::decode(Reader::new(&bytes)), Err(ENOTSUP));
        assert_eq!(SetAttributes::decode(Reader::new(&bytes[..55])), Err(EINVAL));
    }
}
