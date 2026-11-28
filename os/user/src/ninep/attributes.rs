//! Translation between dot-L getattr and the POSIX metadata representation.

use super::wire::{Qid, Reader, Writer, EPROTO};
use crate::{
    stat::{Stat, Timespec},
    EOVERFLOW,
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
