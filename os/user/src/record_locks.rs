//! Advisory byte ranges and their process or open-description ownership.

use crate::{
    lock::{Flock, F_RDLCK, F_UNLCK, F_WRLCK}, EAGAIN, EINVAL, ENOLCK, EOVERFLOW, SEEK_SET,
};

const MAX_LOCKS: usize = 64;
// Finite ranges may end just after the largest off_t. A distinct sentinel
// preserves the original interpretation of a zero length in F_GETLK.
const LIMIT: u64 = i64::MAX as u64 + 1;
const THROUGH_EOF: u64 = u64::MAX;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct LockFile {
    pub(crate) namespace: u64,
    pub(crate) inode: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Owner {
    Process(u32),
    Description(usize),
}

impl Owner {
    fn pid(self) -> i32 {
        match self {
            Self::Process(pid) => pid as i32,
            Self::Description(_) => -1,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Range {
    start: u64,
    end: u64,
}

impl Range {
    pub(crate) fn normalize(base: i64, offset: i64, length: i64) -> Result<Self, u32> {
        let position = base.checked_add(offset).ok_or(EOVERFLOW)?;
        let first = if length < 0 { position.checked_add(length).ok_or(EOVERFLOW)? } else { position };
        let start = u64::try_from(first).map_err(|_| EINVAL)?;
        let end = match length.cmp(&0) {
            core::cmp::Ordering::Less => position as u64,
            core::cmp::Ordering::Equal => THROUGH_EOF,
            core::cmp::Ordering::Greater => {
                let end = start + length as u64;
                if end > LIMIT {
                    return Err(EOVERFLOW);
                }
                end
            }
        };
        Ok(Self { start, end })
    }

    fn overlaps(self, other: Self) -> bool {
        self.start < other.end && other.start < self.end
    }

    fn touches(self, other: Self) -> bool {
        self.start <= other.end && other.start <= self.end
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Record {
    pub(crate) file: LockFile,
    pub(crate) owner: Owner,
    pub(crate) range: Range,
    pub(crate) kind: i16,
}

impl Record {
    const EMPTY: Self = Self {
        file: LockFile { namespace: 0, inode: 0 }, owner: Owner::Process(0),
        range: Range { start: 0, end: 0 }, kind: F_UNLCK,
    };

    pub(crate) fn flock(self) -> Flock {
        let length = self.range.end - self.range.start;
        Flock {
            l_type: self.kind,
            l_whence: SEEK_SET as i16,
            l_start: self.range.start as i64,
            l_len: if self.range.end == THROUGH_EOF || length >= LIMIT { 0 } else { length as i64 },
            l_pid: self.owner.pid(),
        }
    }

    fn same_owner(self, other: Self) -> bool {
        self.file == other.file && self.owner == other.owner
    }
}

pub(crate) struct RecordLocks {
    entries: [Record; MAX_LOCKS],
    len: usize,
}

impl RecordLocks {
    pub(crate) const fn new() -> Self {
        Self { entries: [Record::EMPTY; MAX_LOCKS], len: 0 }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(crate) fn clear_process(&mut self,pid:u32) {
        let mut n=0;
        for i in 0..self.len {if self.entries[i].owner!=Owner::Process(pid){self.entries[n]=self.entries[i];n+=1;}}
        self.len=n;
    }

    pub(crate) fn clear(&mut self, file: LockFile, owner: Owner) {
        let mut current = 0;
        for index in 0..self.len {
            let record = self.entries[index];
            if record.file != file || record.owner != owner {
                self.entries[current] = record;
                current += 1;
            }
        }
        self.len = current;
    }

    pub(crate) fn conflicts(&self, request: Record) -> impl Iterator<Item = Record> + '_ {
        self.entries[..self.len].iter().copied().filter(move |record| {
            request.kind != F_UNLCK && record.file == request.file && record.owner != request.owner
                && (record.kind == F_WRLCK || request.kind == F_WRLCK)
                && record.range.overlaps(request.range)
        })
    }

    pub(crate) fn set(&mut self, request: Record) -> Result<(), u32> {
        *self = self.updated(request)?;
        Ok(())
    }

    pub(crate) fn updated(&self, mut request: Record) -> Result<Self, u32> {
        if self.conflicts(request).next().is_some() {
            return Err(EAGAIN);
        }
        // Existing same-kind ranges are disjoint and non-adjacent. A
        // replacement can join them only by spanning or touching both.
        if matches!(request.kind, F_RDLCK | F_WRLCK) {
            for record in &self.entries[..self.len] {
                if record.same_owner(request) && record.kind == request.kind
                    && record.range.touches(request.range)
                {
                    request.range.start = request.range.start.min(record.range.start);
                    request.range.end = request.range.end.max(record.range.end);
                }
            }
        }
        // Plan the replacement before mutating live ranges. Even an unlock
        // can require an extra slot when it splits the middle of a lock.
        let mut updated = Self::new();
        for &record in &self.entries[..self.len] {
            if !record.same_owner(request) || !record.range.overlaps(request.range) {
                updated.push(record)?;
                continue;
            }
            if record.range.start < request.range.start {
                let range = Range { end: request.range.start, ..record.range };
                updated.push(Record { range, ..record })?;
            }
            if request.range.end < record.range.end && request.range.end < LIMIT {
                let range = Range { start: request.range.end, ..record.range };
                updated.push(Record { range, ..record })?;
            }
        }
        if request.kind != F_UNLCK {
            updated.push(request)?;
        }
        Ok(updated)
    }

    fn push(&mut self, record: Record) -> Result<(), u32> {
        *self.entries.get_mut(self.len).ok_or(ENOLCK)? = record;
        self.len += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: LockFile = LockFile { namespace: 1, inode: 2 };

    fn entry(pid: u32, kind: i16, start: i64, len: i64) -> Record {
        Record { file: FILE, owner: Owner::Process(pid), range: Range::normalize(0, start, len).unwrap(), kind }
    }

    #[test]
    fn failed_split_leaves_existing_ranges_intact() {
        let mut locks = RecordLocks::new();
        locks.set(entry(1, F_WRLCK, 0, 10)).unwrap();
        for index in 1..MAX_LOCKS {
            locks.set(entry(2, F_WRLCK, 20 + index as i64 * 2, 1)).unwrap();
        }
        assert_eq!(locks.set(entry(1, F_UNLCK, 4, 1)), Err(ENOLCK));
        let conflict = locks.conflicts(entry(3, F_RDLCK, 4, 1)).next().unwrap().flock();
        assert_eq!((conflict.l_start, conflict.l_len), (0, 10));
        locks.clear(FILE, Owner::Process(2));
        locks.set(entry(1, F_UNLCK, 4, 1)).unwrap();
        assert!(locks.conflicts(entry(3, F_RDLCK, 4, 1)).next().is_none());
        locks.set(entry(1, F_WRLCK, 4, 1)).unwrap();
        assert_eq!(locks.len, 1);
    }

    #[test]
    fn finite_and_open_ended_ranges_handle_the_largest_offset() {
        let mut locks = RecordLocks::new();
        assert!(matches!(Range::normalize(0, i64::MAX, 2), Err(EOVERFLOW)));
        assert!(matches!(Range::normalize(0, 1, -2), Err(EINVAL)));
        let probe = entry(2, F_WRLCK, i64::MAX, 1);
        locks.set(entry(1, F_RDLCK, i64::MAX, 1)).unwrap();
        assert_eq!(locks.conflicts(probe).next().unwrap().flock().l_len, 1);
        locks.set(entry(1, F_RDLCK, i64::MAX - 1, 0)).unwrap();
        assert_eq!(locks.conflicts(probe).next().unwrap().flock().l_len, 0);
        locks.set(entry(1, F_UNLCK, i64::MAX, 1)).unwrap();
        assert!(locks.conflicts(probe).next().is_none());
    }
}
