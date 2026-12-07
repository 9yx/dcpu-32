//! Framing and scalar encoding shared by 9P endpoints.

pub(super) const HEADER: usize = 7;
pub(super) const READ_HEADER: usize = HEADER + 4;
pub(super) const WRITE_HEADER: usize = HEADER + 4 + 8 + 4;
pub(super) const ACCESS_MODE: u32 = 3;
pub(super) const OPEN_READ_ONLY: u32 = 0;
pub(super) const OPEN_WRITE_ONLY: u32 = 1;
pub(super) const OPEN_READ_WRITE: u32 = 2;
pub(super) const OPEN_LARGEFILE: u32 = 0x8000;
pub(super) const OPEN_DSYNC: u32 = 0o00010000;
pub(super) const OPEN_SYNC: u32 = 0o04000000;
pub(super) const OPEN_SYNC_FLAGS: u32 = OPEN_DSYNC | OPEN_SYNC;
pub(super) const VERSION: &[u8] = b"9P2000.L";
pub(super) const NOTAG: u16 = u16::MAX;
pub(super) const NOFID: u32 = u32::MAX;

/// Publish the POSIX-owned descriptor mask for one generation-tagged task.
pub(super) const THOLDFID: u8 = 240;
/// Native inotify operations through an already-resolved host-export fid.
pub(super) const THOSTWATCH: u8 = 244;
pub(super) const TPROCMAP: u8 = 242;
pub(super) const TPROCFDS: u8 = 238;
pub(super) const TFILESEALS: u8 = 236;
pub(super) const TSTATFS: u8 = 8;
pub(super) const TLOPEN: u8 = 12;
pub(super) const TLCREATE: u8 = 14;
pub(super) const TMKNOD: u8 = 18;
pub(super) const TSYMLINK: u8 = 16;
pub(super) const TREADLINK: u8 = 22;
pub(super) const TGETATTR: u8 = 24;
pub(super) const TSETATTR: u8 = 26;
pub(super) const TREADDIR: u8 = 40;
pub(super) const TFSYNC: u8 = 50;
pub(super) const TLINK: u8 = 70;
pub(super) const TMKDIR: u8 = 72;
pub(super) const TRENAMEAT: u8 = 74;
pub(super) const TUNLINKAT: u8 = 76;
pub(super) const TVERSION: u8 = 100;
pub(super) const TATTACH: u8 = 104;
pub(super) const TFLUSH: u8 = 108;
pub(super) const TWALK: u8 = 110;
pub(super) const TREAD: u8 = 116;
pub(super) const TWRITE: u8 = 118;
pub(super) const TCLUNK: u8 = 120;
/// DCPU-32 local IPC extension for a file backed by shared service RAM.
pub(super) const TGETPAGES: u8 = 210;
/// Release the local page extent held by an opened fid.
pub(super) const TPUTPAGES: u8 = 212;
/// Persist a write epoch on a local writable page extent.
pub(super) const TWRITEPAGES: u8 = 214;
/// Reserve storage for a regular file range addressed through a writable fid.
pub(super) const TALLOCATE: u8 = 216;
/// Report the configured storage mount and process export of a boot root.
pub(super) const TBOOTMOUNT: u8 = 218;
/// Create a nameless inode on the local tmpfs and rebind an unopened fid.
pub(super) const TTMPFILE: u8 = 220;
/// DCPU-32 extension to query data and hole boundaries on an open fid.
pub(super) const TSEEK: u8 = 222;
/// Manage a PTY through the already-open master fid.
pub(super) const TPTYCONTROL: u8 = 224;
pub(super) const TPTYPEEK: u8 = 226;
pub(super) const TPTYATTR: u8 = 228;
pub(super) const TPTYREADSTATE: u8 = 230;
pub(super) const TPTYWRITE: u8 = 232;
/// Query whether a regular file supports storage reservation.
pub(super) const TALLOCSUPPORT: u8 = 234;
pub(super) const RLERROR: u8 = 7;
/// Minimum negotiated frame size, including the full Rlopen/Rlcreate reply.
pub const MIN_MSIZE: usize = 24;
pub(super) const MAX_WALK: usize = 16;
pub(super) const EPROTO: u32 = 71;

/// Object identity as published by the export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Qid {
    pub kind: u8,
    pub version: u32,
    pub path: u64,
}

/// A directory entry with the server's continuation cookie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirectoryEntry<'a> {
    pub qid: Qid,
    pub next: u64,
    pub kind: u8,
    pub name: &'a [u8],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatFs {
    pub kind: u32,
    pub block_size: u32,
    pub blocks: u64,
    pub blocks_free: u64,
    pub blocks_available: u64,
    pub files: u64,
    pub files_free: u64,
    pub id: u64,
    pub name_max: u32,
}

impl StatFs {
    pub(super) fn from_posix(kind: u32, stats: crate::statvfs::StatVfs) -> Self {
        Self {
            kind,
            block_size: stats.f_frsize,
            blocks: stats.f_blocks,
            blocks_free: stats.f_bfree,
            blocks_available: stats.f_bavail,
            files: stats.f_files,
            files_free: stats.f_ffree,
            id: u64::from(stats.f_fsid),
            name_max: stats.f_namemax,
        }
    }

    pub(super) fn posix(self, flags: u32) -> Result<crate::statvfs::StatVfs, u32> {
        Ok(crate::statvfs::StatVfs {
            f_bsize: self.block_size,
            f_frsize: self.block_size,
            f_blocks: self.blocks,
            f_bfree: self.blocks_free,
            f_bavail: self.blocks_available,
            f_files: self.files,
            f_ffree: self.files_free,
            f_favail: self.files_free,
            f_fsid: u32::try_from(self.id).map_err(|_| crate::EOVERFLOW)?,
            f_flag: flags,
            f_namemax: self.name_max,
            ..Default::default()
        })
    }

    pub(super) fn encode(self, writer: &mut Writer<'_>) -> Option<usize> {
        writer.u32(self.kind)?;
        writer.u32(self.block_size)?;
        writer.u64(self.blocks)?;
        writer.u64(self.blocks_free)?;
        writer.u64(self.blocks_available)?;
        writer.u64(self.files)?;
        writer.u64(self.files_free)?;
        writer.u64(self.id)?;
        writer.u32(self.name_max)?;
        Some(writer.len())
    }

    pub(super) fn decode(mut reader: Reader<'_>) -> Option<Self> {
        let result = Self {
            kind: reader.u32()?,
            block_size: reader.u32()?,
            blocks: reader.u64()?,
            blocks_free: reader.u64()?,
            blocks_available: reader.u64()?,
            files: reader.u64()?,
            files_free: reader.u64()?,
            id: reader.u64()?,
            name_max: reader.u32()?,
        };
        reader.done().then_some(result)
    }
}

impl<'a> DirectoryEntry<'a> {
    pub(super) const HEADER_BYTES: usize = Qid::SIZE + 8 + 1 + 2;

    pub(super) fn from_wire(body: &mut Reader<'a>) -> Option<Self> {
        Some(Self {
            qid: Qid::decode(body)?,
            next: body.u64()?,
            kind: body.take(1)?[0],
            name: body.string()?,
        })
    }

    pub(super) fn write(self, output: &mut Writer<'_>) -> Option<()> {
        let length = u16::try_from(self.name.len()).ok()?;
        let record = output.reserve(Self::HEADER_BYTES + usize::from(length))?;
        let mut record = Writer::new(record);
        self.qid.encode(record.reserve(Qid::SIZE)?);
        record.u64(self.next)?;
        record.bytes(&[self.kind])?;
        record.string(self.name)
    }
}

impl Qid {
    pub(super) const SIZE: usize = 13;

    /// Build a QID from a directory entry's file type and a stable object ID.
    pub fn from_dirent(kind: u8, path: u64) -> Self {
        let kind = match kind {
            crate::dirent::DT_DIR => 0x80,
            crate::dirent::DT_LNK => 0x02,
            _ => 0,
        };
        Self { kind, version: 0, path }
    }

    pub(super) fn encode(self, out: &mut [u8]) {
        out[0] = self.kind;
        out[1..5].copy_from_slice(&self.version.to_le_bytes());
        out[5..13].copy_from_slice(&self.path.to_le_bytes());
    }

    pub(super) fn decode(body: &mut Reader<'_>) -> Option<Self> {
        Some(Self {
            kind: body.take(1)?[0],
            version: body.u32()?,
            path: body.u64()?,
        })
    }
}

pub(super) struct Frame<'a> {
    pub kind: u8,
    pub tag: u16,
    pub body: Reader<'a>,
}

impl<'a> Frame<'a> {
    pub fn decode(bytes: &'a [u8]) -> Option<Self> {
        let mut reader = Reader(bytes);
        if reader.u32()? as usize != bytes.len() {
            return None;
        }
        let kind = reader.take(1)?[0];
        let tag = reader.u16()?;
        Some(Self {
            kind,
            tag,
            body: reader,
        })
    }
}

pub(super) struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self(bytes)
    }

    pub fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(len)?;
        self.0 = tail;
        Some(head)
    }

    pub fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    pub fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    pub fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    pub fn string(&mut self) -> Option<&'a [u8]> {
        let len = self.u16()?;
        self.take(usize::from(len))
    }

    pub fn done(&self) -> bool {
        self.0.is_empty()
    }
}

pub(super) struct Writer<'a> {
    data: &'a mut [u8],
    len: usize,
}

impl<'a> Writer<'a> {
    pub fn new(data: &'a mut [u8]) -> Self {
        Self { data, len: 0 }
    }

    pub fn reserve(&mut self, size: usize) -> Option<&mut [u8]> {
        let end = self.len.checked_add(size)?;
        let bytes = self.data.get_mut(self.len..end)?;
        self.len = end;
        Some(bytes)
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn bytes(&mut self, input: &[u8]) -> Option<()> {
        self.reserve(input.len())?.copy_from_slice(input);
        Some(())
    }

    pub fn u16(&mut self, value: u16) -> Option<()> {
        self.bytes(&value.to_le_bytes())
    }

    pub fn u32(&mut self, value: u32) -> Option<()> {
        self.bytes(&value.to_le_bytes())
    }

    pub fn u64(&mut self, value: u64) -> Option<()> {
        self.bytes(&value.to_le_bytes())
    }

    pub fn string(&mut self, value: &[u8]) -> Option<()> {
        self.u16(value.len().try_into().ok()?)?;
        self.bytes(value)
    }
}

pub(super) fn header(out: &mut [u8], kind: u8, tag: u16, body_len: usize) -> usize {
    let len = HEADER + body_len;
    out[..4].copy_from_slice(&(len as u32).to_le_bytes());
    out[4] = kind;
    out[5..HEADER].copy_from_slice(&tag.to_le_bytes());
    len
}
