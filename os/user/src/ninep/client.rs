//! Synchronous 9P2000.L client over an injected buffered transport.

use super::{
    attributes::{self, SetAttributes},
    wire::{
        self, DirectoryEntry, Frame, Qid, Reader, StatFs, Writer, EPROTO, HEADER, MAX_WALK, MIN_MSIZE,
        NOFID, NOTAG, READ_HEADER, VERSION,
    },
};
use crate::{stat::Stat, EINVAL, EMFILE, EOVERFLOW, ERANGE};

/// A handle allocated by one client session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fid(pub(super) u32);

#[derive(Debug, PartialEq, Eq)]
pub enum Walk {
    Complete { fid: Fid, qid: Option<Qid> },
    // A partial walk leaves the destination fid unbound.
    Partial { count: u16 },
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcpu32_os_abi::{ARCHIVE_FRAME_MAX, IO_BUFFER_MAX};

    #[test]
    fn negotiation_rejects_invalid_frames() {
        const VERSION_512: &[u8] = b"\x15\0\0\0\x65\xff\xff\0\x02\0\0\x08\x009P2000.L";
        for (index, value) in [(0, 22), (4, 103), (5, 0), (8, 3), (20, b'u')] {
            let mut storage = [0; 512];
            let mut exchanges = 0;
            let mut client = Client::new(&mut storage, |buffer: &mut [u8], count| {
                assert_eq!(count, 21);
                assert_eq!(
                    &buffer[..count],
                    b"\x15\0\0\0\x64\xff\xff\0\x02\0\0\x08\x009P2000.L"
                );
                buffer[..21].copy_from_slice(VERSION_512);
                buffer[index] = value;
                exchanges += 1;
                Ok(21)
            });
            assert_eq!(client.negotiate(), Err(EPROTO));
            assert_eq!(client.attach(0, b"", b""), Err(EPROTO));
            assert_eq!(exchanges, 1);
        }
    }

    #[test]
    fn archive_negotiation_retries_with_a_consistent_legacy_size() {
        let mut storage = [0; ARCHIVE_FRAME_MAX];
        let mut exchanges = 0;
        let mut client = Client::new(&mut storage, |buffer: &mut [u8], count| {
            exchanges += 1;
            assert_eq!(count, 21);
            assert_eq!(buffer[4], wire::TVERSION);
            let proposed = u32::from_le_bytes(buffer[7..11].try_into().unwrap()) as usize;
            assert_eq!(proposed, buffer.len());
            if exchanges == 1 {
                assert_eq!(proposed, ARCHIVE_FRAME_MAX);
                return Err(EINVAL);
            }
            assert_eq!(proposed, IO_BUFFER_MAX);
            buffer[4] = wire::TVERSION + 1;
            Ok(count)
        });
        assert_eq!(client.negotiate_with_fallback(IO_BUFFER_MAX), Ok(IO_BUFFER_MAX));
        assert_eq!(exchanges, 2);
    }

    #[test]
    fn archive_frame_delivers_a_full_page_in_one_read() {
        let mut storage = [0; ARCHIVE_FRAME_MAX];
        let mut reads = 0;
        let mut client = Client::new(&mut storage, |buffer: &mut [u8], request| {
            assert_eq!(buffer.len(), ARCHIVE_FRAME_MAX);
            if buffer[4] == wire::TVERSION {
                buffer[4] += 1;
                return Ok(request);
            }
            reads += 1;
            assert_eq!(buffer[4], wire::TREAD);
            assert_eq!(request, 23);
            assert_eq!(u32::from_le_bytes(buffer[19..23].try_into().unwrap()) as usize, IO_BUFFER_MAX);
            let tag = u16::from_le_bytes(buffer[5..7].try_into().unwrap());
            let end = READ_HEADER + IO_BUFFER_MAX;
            buffer[7..11].copy_from_slice(&(IO_BUFFER_MAX as u32).to_le_bytes());
            buffer[11..end].fill(0x5a);
            Ok(wire::header(buffer, wire::TREAD + 1, tag, end - HEADER))
        });
        assert_eq!(client.negotiate_with_fallback(IO_BUFFER_MAX), Ok(ARCHIVE_FRAME_MAX));
        let file = Opened { fid: Fid(1), qid: Qid { kind: 0, version: 0, path: 1 }, iounit: 0 };
        let mut output = [0; IO_BUFFER_MAX];
        assert_eq!(client.read(file, 0, &mut output), Ok(IO_BUFFER_MAX));
        assert_eq!(output, [0x5a; IO_BUFFER_MAX]);
        assert_eq!(reads, 1);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opened {
    pub fid: Fid,
    pub qid: Qid,
    iounit: u32,
}

pub struct DirectoryBatch<'a>(Reader<'a>);

impl<'a> DirectoryBatch<'a> {
    pub fn next_entry(&mut self) -> Result<Option<DirectoryEntry<'a>>, u32> {
        if self.0.done() {
            return Ok(None);
        }
        DirectoryEntry::from_wire(&mut self.0)
            .map(Some)
            .ok_or(EPROTO)
    }
}

/// Detect repeated page boundaries without treating continuation cookies as offsets.
pub(super) struct DirectoryProgress {
    checkpoint: u64,
    interval: u64,
    remaining: u64,
}

impl DirectoryProgress {
    pub(super) fn new(cursor: u64) -> Self {
        Self { checkpoint: cursor, interval: 1, remaining: 1 }
    }

    pub(super) fn advance(&mut self, next: u64) -> Result<(), u32> {
        if next == self.checkpoint {
            return Err(EPROTO);
        }
        self.remaining -= 1;
        if self.remaining == 0 {
            self.checkpoint = next;
            self.interval = self.interval.saturating_mul(2);
            self.remaining = self.interval;
        }
        Ok(())
    }
}

pub trait FrameExchange {
    fn exchange(&mut self, frame: &mut [u8], request: usize) -> Result<usize, u32>;
}

impl<F: FnMut(&mut [u8], usize) -> Result<usize, u32>> FrameExchange for F {
    fn exchange(&mut self, frame: &mut [u8], request: usize) -> Result<usize, u32> {
        self(frame, request)
    }
}

pub(super) enum MountExchange {
    Direct(fn(&mut [u8], usize) -> Result<usize, u32>),
    Namespace(usize, fn(usize, &mut [u8], usize) -> Result<usize, u32>),
}

impl FrameExchange for MountExchange {
    fn exchange(&mut self, frame: &mut [u8], request: usize) -> Result<usize, u32> {
        match self {
            Self::Direct(send) => send(frame, request),
            Self::Namespace(group, send) => send(*group, frame, request),
        }
    }
}

/// The transport replaces the specified request prefix with a reply. A
/// completed exchange, including an error, must leave no request in flight.
pub struct Client<'a, F> {
    buffer: &'a mut [u8],
    exchange: F,
    state: ClientState,
}

#[derive(Clone, Copy)]
pub(super) struct ClientState {
    msize: usize,
    tag: u16,
    next_fid: u32,
}

impl ClientState {
    pub(super) const NEW: Self = Self { msize: 0, tag: 0, next_fid: 0 };
}

impl<'a, F: FnMut(&mut [u8], usize) -> Result<usize, u32>> Client<'a, F> {
    pub const fn new(buffer: &'a mut [u8], exchange: F) -> Self {
        Self::with_state(buffer, exchange, ClientState::NEW)
    }
}

impl<'a, F: FrameExchange> Client<'a, F> {

    pub(super) const fn with_state(buffer: &'a mut [u8], exchange: F, state: ClientState) -> Self {
        Self { buffer, exchange, state }
    }

    pub(super) fn state(&self) -> ClientState {
        self.state
    }

    pub fn negotiate(&mut self) -> Result<usize, u32> {
        self.negotiate_limit(self.buffer.len())
    }

    pub(super) fn negotiate_with_fallback(&mut self, legacy: usize) -> Result<usize, u32> {
        match self.negotiate() {
            Err(EINVAL) if self.buffer.len() > legacy => self.negotiate_limit(legacy),
            result => result,
        }
    }

    fn negotiate_limit(&mut self, limit: usize) -> Result<usize, u32> {
        let proposed = u32::try_from(limit).map_err(|_| EOVERFLOW)?;
        self.state.msize = 0;
        let mut reply = self.exchange_frame(wire::TVERSION, NOTAG, limit, |out| {
            out.u32(proposed)?;
            out.string(VERSION)
        })?;
        let size = reply.u32().ok_or(EPROTO)? as usize;
        if reply.string() != Some(VERSION)
            || !reply.done()
            || !(MIN_MSIZE..=proposed as usize).contains(&size)
        {
            return Err(EPROTO);
        }
        self.state.msize = size;
        Ok(size)
    }

    pub fn attach(&mut self, uid: u32, user: &[u8], export: &[u8]) -> Result<(Fid, Qid), u32> {
        let fid = self.allocate()?;
        let mut reply = self.request(wire::TATTACH, |out| {
            out.u32(fid.0)?;
            out.u32(NOFID)?;
            out.string(user)?;
            out.string(export)?;
            out.u32(uid)
        })?;
        let qid = Qid::decode(&mut reply).ok_or(EPROTO)?;
        if !reply.done() {
            return Err(EPROTO);
        }
        Ok((fid, qid))
    }

    /// Consume the longest prefix for which both Twalk and a full Rwalk fit.
    pub(super) fn walk_chunk<'b>(
        &mut self, source: Fid, components: &mut core::iter::Peekable<impl Iterator<Item = &'b [u8]>>,
    ) -> Result<Walk, u32> {
        let msize = self.state.msize;
        if msize == 0 { return Err(EPROTO); }
        let mut available = msize - HEADER - 10; // fid, newfid, nwname
        let max_qids = self.walk_reply_capacity();
        let mut names = [&[][..]; MAX_WALK];
        let mut count = 0;
        for slot in names.iter_mut().take(max_qids) {
            let Some(name) = components.next_if(|name| name.len() <= u16::MAX as usize
                && name.len() + 2 <= available) else { break; };
            *slot = name;
            available -= 2 + name.len();
            count += 1;
        }
        if count == 0 && components.peek().is_some() {
            return Err(EOVERFLOW);
        }
        self.walk(source, &names[..count])
    }

    fn walk_reply_capacity(&self) -> usize {
        self.state.msize.saturating_sub(HEADER + 2) / Qid::SIZE
    }

    pub fn walk(&mut self, source: Fid, names: &[&[u8]]) -> Result<Walk, u32> {
        if names.len() > MAX_WALK {
            return Err(EINVAL);
        }
        if self.state.msize == 0 {
            return Err(EPROTO);
        }
        if names.len() > self.walk_reply_capacity() {
            return Err(EOVERFLOW);
        }
        let fid = self.allocate()?;
        let mut reply = self.request(wire::TWALK, |out| {
            out.u32(source.0)?;
            out.u32(fid.0)?;
            out.u16(names.len() as u16)?;
            for name in names {
                out.string(name)?;
            }
            Some(())
        })?;
        let count = reply.u16().ok_or(EPROTO)?;
        if usize::from(count) > names.len() || (count == 0 && !names.is_empty()) {
            return Err(EPROTO);
        }
        let mut qid = None;
        for _ in 0..count {
            qid = Some(Qid::decode(&mut reply).ok_or(EPROTO)?);
        }
        if !reply.done() {
            return Err(EPROTO);
        }
        if usize::from(count) == names.len() {
            Ok(Walk::Complete { fid, qid })
        } else {
            Ok(Walk::Partial { count })
        }
    }

    pub fn getattr(&mut self, fid: Fid, device: u32) -> Result<(Qid, Stat), u32> {
        let reply = self.request(wire::TGETATTR, |out| {
            out.u32(fid.0)?;
            out.u64(attributes::BASIC)
        })?;
        attributes::decode(reply, device)
    }

    pub(crate) fn getattr_birth(&mut self, fid: Fid, device: u32) -> Result<(Qid, Stat, Option<crate::stat::Timespec>), u32> {
        let reply = self.request(wire::TGETATTR, |out| {
            out.u32(fid.0)?;
            out.u64(attributes::BASIC | attributes::BTIME)
        })?;
        attributes::decode_extended(reply, device)
    }

    pub(crate) fn pty_read_state(&mut self, file: Opened) -> Result<Option<crate::pty::PtyReadState>, u32> {
        let mut reply = self.request(wire::TPTYREADSTATE, |out| out.u32(file.fid.0))?;
        if reply.done() {
            return Ok(None);
        }
        let controls = reply.u16().ok_or(EPROTO)?;
        let available = reply.u32().ok_or(EPROTO)? as usize;
        let received = reply.u32().ok_or(EPROTO)?;
        if !reply.done() {
            return Err(EPROTO);
        }
        Ok(Some(crate::pty::PtyReadState { controls, available, received }))
    }

    pub(crate) fn pty_attrs(
        &mut self, file: Opened, change: Option<(u32, crate::termios::Termios)>,
    ) -> Result<crate::termios::Termios, u32> {
        use crate::termios::Termios;
        let mut reply = self.request(wire::TPTYATTR, |out| {
            out.u32(file.fid.0)?;
            if let Some((action, attrs)) = change {
                out.u32(action)?;
                out.bytes(&attrs.to_wire())?;
            }
            Some(())
        })?;
        let bytes = reply.take(Termios::WIRE_LEN).ok_or(EPROTO)?;
        if !reply.done() {
            return Err(EPROTO);
        }
        Ok(Termios::from_wire(bytes.try_into().unwrap()))
    }

    pub(crate) fn pty_control(&mut self, file: Opened, control: crate::pty::PtyControl) -> Result<u32, u32> {
        use crate::pty::PtyControl;
        let mut reply = self.request(wire::TPTYCONTROL, |out| {
            out.u32(file.fid.0)?;
            match control {
                PtyControl::Name => out.u32(0),
                PtyControl::Grant { uid, gid } => {
                    out.u32(1)?;
                    out.u32(uid)?;
                    out.u32(gid)
                }
                PtyControl::Unlock => out.u32(2),
                PtyControl::Events => out.u32(3),
                PtyControl::Consume { count } => {
                    out.u32(4)?;
                    out.u32(count)
                }
                PtyControl::WindowSize => out.u32(5),
                PtyControl::SetWindowSize(size) => {
                    out.u32(6)?;
                    out.u32(size.encode())
                }
                PtyControl::Flush { queue } => {
                    out.u32(7)?;
                    out.u32(queue)
                }
                PtyControl::Flow { action } => {
                    out.u32(8)?;
                    out.u32(action)
                }
                PtyControl::Drain => out.u32(9),
                PtyControl::SendBreak => out.u32(10),
                PtyControl::TakeEvents => out.u32(11),
                PtyControl::AttributesDrainReady => out.u32(12),
                PtyControl::WriteReady { first } => {
                    out.u32(13)?;
                    out.u32(u32::from(first))
                }
                PtyControl::FlowReady { action } => {
                    out.u32(14)?;
                    out.u32(action)
                }
                PtyControl::OutputGeneration => out.u32(15),
            }
        })?;
        let value = reply.u32().ok_or(EPROTO)?;
        if !reply.done() { return Err(EPROTO); }
        Ok(value)
    }

    pub(super) fn getattr_access(&mut self, fid: Fid) -> Result<(Qid, crate::credentials::FileAccess), u32> {
        let reply = self.request(wire::TGETATTR, |out| {
            out.u32(fid.0)?;
            out.u64(attributes::ACCESS)
        })?;
        attributes::decode_access(reply)
    }

    pub fn stat_fs(&mut self, fid: Fid) -> Result<StatFs, u32> {
        let reply = self.request(wire::TSTATFS, |out| out.u32(fid.0))?;
        StatFs::decode(reply).ok_or(EPROTO)
    }

    pub(super) fn boot_mount(&mut self, fid: Fid, output: &mut [u8]) -> Result<(usize, bool), u32> {
        let mut reply = self.request(wire::TBOOTMOUNT, |out| out.u32(fid.0))?;
        let proc = match reply.take(1) {
            Some([0]) => false,
            Some([1]) => true,
            _ => return Err(EPROTO),
        };
        let member = reply.string().ok_or(EPROTO)?;
        if !reply.done() {
            return Err(EPROTO);
        }
        let end = member.len() + 1;
        let path = output.get_mut(..end).ok_or(crate::EOVERFLOW)?;
        path[0] = b'/';
        path[1..].copy_from_slice(member);
        dcpu32_os_abi::boot_mount_member(path).ok_or(EPROTO)?;
        Ok((end, proc))
    }

    pub(super) fn shared_extent(&mut self, file: Opened, writer: Option<Opened>) -> Result<crate::SharedExtent, u32> {
        let mut reply = self.request(wire::TGETPAGES, |out| {
            out.u32(file.fid.0)?;
            if let Some(writer) = writer {
                out.u32(writer.fid.0)?;
            }
            Some(())
        })?;
        let address = reply.u32().ok_or(EPROTO)?;
        let bytes = reply.u32().ok_or(EPROTO)?;
        if !reply.done() {
            return Err(EPROTO);
        }
        Ok(crate::SharedExtent { address, bytes })
    }

    pub(super) fn release_extent(&mut self, file: Opened) -> Result<(), u32> {
        let reply = self.request(wire::TPUTPAGES, |out| out.u32(file.fid.0))?;
        if reply.done() { Ok(()) } else { Err(EPROTO) }
    }

    pub(super) fn write_extent(&mut self, file: Opened, range: core::ops::Range<u32>) -> Result<(), u32> {
        let reply = self.request(wire::TWRITEPAGES, |out| {
            out.u32(file.fid.0)?;
            out.u32(range.start)?;
            out.u32(range.end)
        })?;
        if reply.done() { Ok(()) } else { Err(EPROTO) }
    }

    pub fn read_link(&mut self, fid: Fid, output: &mut [u8]) -> Result<usize, u32> {
        let target = self.link_target(fid)?;
        output
            .get_mut(..target.len())
            .ok_or(ERANGE)?
            .copy_from_slice(target);
        Ok(target.len())
    }

    pub(super) fn link_target(&mut self, fid: Fid) -> Result<&[u8], u32> {
        let mut reply = self.request(wire::TREADLINK, |out| out.u32(fid.0))?;
        let target = reply.string().ok_or(EPROTO)?;
        if !reply.done() || target.contains(&0) {
            return Err(EPROTO);
        }
        Ok(target)
    }

    /// Flags use the Linux bit values defined by 9P2000.L.
    pub fn open(&mut self, fid: Fid, flags: u32) -> Result<Opened, u32> {
        let reply = self.request(wire::TLOPEN, |out| {
            out.u32(fid.0)?;
            out.u32(flags)
        })?;
        Self::opened(fid, reply)
    }

    /// Create a regular file and bind the creation directory fid to it.
    pub fn create(&mut self, fid: Fid, name: &[u8], flags: u32, mode: u32, gid: u32) -> Result<Opened, u32> {
        let reply = self.request(wire::TLCREATE, |out| {
            out.u32(fid.0)?;
            out.string(name)?;
            out.u32(flags)?;
            out.u32(mode)?;
            out.u32(gid)
        })?;
        Self::opened(fid, reply)
    }

    pub(super) fn hold_fid(&mut self, from:Fid)->Result<Fid,u32>{
        let target=self.allocate()?;
        let reply=self.request(wire::THOLDFID, |out| {out.u32(from.0)?;out.u32(target.0)})?;
        if reply.done(){Ok(target)}else{Err(EPROTO)}
    }
    pub(super) fn proc_mapping(&mut self, lease: u32, file: crate::filesystem::MapFileIdentity, name: &[u8]) -> Result<(), u32> {
        let reply = self.request(wire::TPROCMAP, |out| {
            out.u32(lease)?;
            out.u32(file.device)?;
            out.u64(file.inode)?;
            out.u32(file.address)?;
            out.u64(file.offset)?;
            out.string(name)
        })?;
        if reply.done() { Ok(()) } else { Err(EPROTO) }
    }

    pub(super) fn proc_fds(&mut self, pid: u32, mask: u32, exe: bool) -> Result<(),u32> {
        let reply=self.request(wire::TPROCFDS, |out| {
            out.u32(pid)?;out.u32(mask)?;out.u32(u32::from(exe))
        })?;
        if reply.done() { Ok(()) } else { Err(EPROTO) }
    }

    pub(super) fn file_seals(&mut self, fid: Fid, op: u32, arg: u32) -> Result<u32, u32> {
        let mut reply = self.request(wire::TFILESEALS, |out| {
            out.u32(fid.0)?;
            out.u32(op)?;
            out.u32(arg)
        })?;
        let bits = reply.u32().ok_or(EPROTO)?;
        if !reply.done() { return Err(EPROTO); }
        Ok(bits)
    }

    pub(super) fn create_unnamed(&mut self, fid: Fid, mode: u32, uid: u32, gid: u32) -> Result<Qid, u32> {
        let mut reply = self.request(wire::TTMPFILE, |out| {
            out.u32(fid.0)?;
            out.u32(mode)?;
            out.u32(uid)?;
            out.u32(gid)
        })?;
        let qid = Qid::decode(&mut reply).ok_or(EPROTO)?;
        if !reply.done() {
            return Err(EPROTO);
        }
        Ok(qid)
    }

    pub fn mkdir(&mut self, fid: Fid, name: &[u8], mode: u32, gid: u32) -> Result<Qid, u32> {
        let mut reply = self.request(wire::TMKDIR, |out| {
            out.u32(fid.0)?;
            out.string(name)?;
            out.u32(mode)?;
            out.u32(gid)
        })?;
        let qid = Qid::decode(&mut reply).ok_or(EPROTO)?;
        if !reply.done() {
            return Err(EPROTO);
        }
        Ok(qid)
    }

    pub fn unlink(&mut self, directory: Fid, name: &[u8], flags: u32) -> Result<(), u32> {
        let reply = self.request(wire::TUNLINKAT, |out| {
            out.u32(directory.0)?;
            out.string(name)?;
            out.u32(flags)
        })?;
        if !reply.done() {
            return Err(EPROTO);
        }
        Ok(())
    }

    pub fn mknod_socket(&mut self, directory: Fid, name: &[u8], mode: u32, gid: u32) -> Result<Qid, u32> {
        self.mknod(directory, name, crate::stat::S_IFSOCK | mode, gid, 0)
    }

    pub fn mknod_fifo(&mut self, directory: Fid, name: &[u8], mode: u32, gid: u32) -> Result<Qid, u32> {
        self.mknod(directory, name, crate::stat::S_IFIFO | mode, gid, 0)
    }

    pub(crate) fn mknod_device(
        &mut self, directory: Fid, name: &[u8], mode: u32, gid: u32, device: u32,
    ) -> Result<Qid, u32> {
        self.mknod(directory, name, mode, gid, device)
    }

    fn mknod(&mut self, directory: Fid, name: &[u8], mode: u32, gid: u32, device: u32) -> Result<Qid, u32> {
        let mut reply = self.request(wire::TMKNOD, |out| {
            out.u32(directory.0)?;
            out.string(name)?;
            out.u32(mode)?;
            out.u32(device >> 16)?;
            out.u32(device & u32::from(u16::MAX))?;
            out.u32(gid)
        })?;
        let qid = Qid::decode(&mut reply).ok_or(EPROTO)?;
        Self::empty(reply)?;
        Ok(qid)
    }

    pub fn symlink(&mut self, directory: Fid, name: &[u8], target: &[u8], gid: u32) -> Result<Qid, u32> {
        let mut reply = self.request(wire::TSYMLINK, |out| {
            out.u32(directory.0)?;
            out.string(name)?;
            out.string(target)?;
            out.u32(gid)
        })?;
        let qid = Qid::decode(&mut reply).ok_or(EPROTO)?;
        Self::empty(reply)?;
        Ok(qid)
    }

    pub fn link(&mut self, directory: Fid, target: Fid, name: &[u8]) -> Result<(), u32> {
        let reply = self.request(wire::TLINK, |out| {
            out.u32(directory.0)?;
            out.u32(target.0)?;
            out.string(name)
        })?;
        Self::empty(reply)
    }

    pub fn rename_at(&mut self, old_dir: Fid, old_name: &[u8], new_dir: Fid, new_name: &[u8]) -> Result<(), u32> {
        let reply = self.request(wire::TRENAMEAT, |out| {
            out.u32(old_dir.0)?;
            out.string(old_name)?;
            out.u32(new_dir.0)?;
            out.string(new_name)
        })?;
        Self::empty(reply)
    }

    pub fn setattr(&mut self, fid: Fid, attributes: SetAttributes) -> Result<(), u32> {
        let reply = self.request(wire::TSETATTR, |out| {
            out.u32(fid.0)?;
            attributes.encode(out)
        })?;
        Self::empty(reply)
    }

    pub fn sync(&mut self, file: Opened, data_only: bool) -> Result<(), u32> {
        let reply = self.request(wire::TFSYNC, |out| {
            out.u32(file.fid.0)?;
            out.u32(u32::from(data_only))
        })?;
        Self::empty(reply)
    }

    pub(super) fn host_watch(
        &mut self,
        fid: Fid,
        watch: crate::linux_inotify::HostWatch,
        output: &mut [u8],
    ) -> Result<usize, u32> {
        let mut reply = self.request(wire::THOSTWATCH, |out| {
            out.u32(fid.0)?;
            out.u32(watch.op)?;
            out.u32(watch.instance)?;
            out.u32(watch.wd as u32)?;
            out.u32(watch.mask)?;
            out.u32(output.len() as u32)
        })?;
        let n = reply.u32().ok_or(EPROTO)? as usize;
        let bytes = reply.take(n).ok_or(EPROTO)?;
        if !reply.done() {
            return Err(EPROTO);
        }
        output.get_mut(..n).ok_or(EPROTO)?.copy_from_slice(bytes);
        Ok(n)
    }

    pub(super) fn seek_region(&mut self, file: Opened, offset: u64, whence: u32) -> Result<Option<u64>, u32> {
        let mut reply = match self.request(wire::TSEEK, |out| {
            out.u32(file.fid.0)?;
            out.u64(offset)?;
            out.u32(whence)
        }) {
            Ok(reply) => reply,
            Err(38 | crate::ENOTSUP) => return Ok(None),
            Err(error) => return Err(error),
        };
        let position = reply.u64().filter(|&position| position >= offset).ok_or(EPROTO)?;
        Self::empty(reply)?;
        Ok(Some(position))
    }

    pub(super) fn supports_allocation(&mut self, fid: Fid) -> Result<bool, u32> {
        let mut reply = match self.request(wire::TALLOCSUPPORT, |out| out.u32(fid.0)) {
            Ok(reply) => reply,
            Err(crate::ENOSYS | crate::EOPNOTSUPP) => return Ok(false),
            Err(error) => return Err(error),
        };
        let supported = match reply.take(1) {
            Some([0]) => false,
            Some([1]) => true,
            _ => return Err(EPROTO),
        };
        Self::empty(reply)?;
        Ok(supported)
    }

    pub(super) fn reserve_space(&mut self, file: Opened, range: core::ops::Range<u64>) -> Result<(), u32> {
        let length = range.end.checked_sub(range.start).ok_or(crate::EINVAL)?;
        let reply = self.request(wire::TALLOCATE, |out| {
            out.u32(file.fid.0)?;
            out.u64(range.start)?;
            out.u64(length)
        }).map_err(|error| if error == 38 { crate::EOPNOTSUPP } else { error })?;
        Self::empty(reply)
    }

    fn empty(reply: Reader<'_>) -> Result<(), u32> {
        if reply.done() { Ok(()) } else { Err(EPROTO) }
    }

    fn opened(fid: Fid, mut reply: Reader<'_>) -> Result<Opened, u32> {
        let qid = Qid::decode(&mut reply).ok_or(EPROTO)?;
        let iounit = reply.u32().ok_or(EPROTO)?;
        if !reply.done() {
            return Err(EPROTO);
        }
        Ok(Opened { fid, qid, iounit })
    }

    /// Send one write, bounded by the negotiated msize and iounit.
    pub fn write(&mut self, file: Opened, offset: u64, input: &[u8]) -> Result<usize, u32> {
        let limit = self.write_limit(file)?;
        if input.is_empty() { return Ok(0); }
        self.write_packet(file, offset, &input[..input.len().min(limit)])
    }

    /// Ask the server to validate a zero-byte stream write.
    pub(super) fn write_empty(&mut self, file: Opened) -> Result<usize, u32> {
        self.write_packet(file, 0, &[])
    }

    pub(super) fn write_pty_input(&mut self, file: Opened, input: &[u8]) -> Result<(Result<usize, u32>, u32), u32> {
        let count = input.len().min(self.write_limit(file)?);
        let mut reply = self.request(wire::TPTYWRITE, |out| {
            out.u32(file.fid.0)?;
            out.u64(0)?;
            out.u32(count as u32)?;
            out.bytes(&input[..count])
        })?;
        let error = reply.u32().ok_or(EPROTO)?;
        let written = reply.u32().ok_or(EPROTO)? as usize;
        let events = reply.u32().ok_or(EPROTO)?;
        if written > count || (error != 0 && written != 0) || !reply.done() {
            return Err(EPROTO);
        }
        Ok((if error == 0 { Ok(written) } else { Err(error) }, events))
    }

    /// Split a regular-file write at transport boundaries. A short Rwrite
    /// ends the operation even when the caller supplied more data.
    pub(super) fn write_file(&mut self, file: Opened, offset: u64, input: &[u8]) -> Result<usize, u32> {
        if input.is_empty() { return Ok(0); }
        let limit = self.write_limit(file)?;
        let room = usize::try_from(u64::MAX - offset).unwrap_or(usize::MAX);
        if room == 0 { return Err(EOVERFLOW); }
        let mut done = 0;
        for chunk in input[..input.len().min(room)].chunks(limit) {
            match self.write_packet(file, offset + done as u64, chunk) {
                Ok(n) => {
                    done += n;
                    if n < chunk.len() { break; }
                }
                Err(_) if done != 0 => break,
                Err(errno) => return Err(errno),
            }
        }
        Ok(done)
    }

    pub(super) fn write_limit(&self, file: Opened) -> Result<usize, u32> {
        let limit = Self::limit(self.state.msize, wire::WRITE_HEADER, file.iounit);
        if limit == 0 { Err(EPROTO) } else { Ok(limit) }
    }

    fn write_packet(&mut self, file: Opened, offset: u64, input: &[u8]) -> Result<usize, u32> {
        let count = input.len();
        let mut reply = self.request(wire::TWRITE, |out| {
            out.u32(file.fid.0)?;
            out.u64(offset)?;
            out.u32(count as u32)?;
            out.bytes(input)
        })?;
        let written = reply.u32().ok_or(EPROTO)? as usize;
        if written > count || !reply.done() {
            return Err(EPROTO);
        }
        Ok(written)
    }

    /// One transfer. A short result is allowed by the negotiated msize,
    /// server iounit, end of file or a partial read on the server.
    pub fn read(&mut self, file: Opened, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let data = self.read_packet(wire::TREAD, file, offset, output.len())?;
        output[..data.len()].copy_from_slice(data);
        Ok(data.len())
    }

    /// Fetch one page starting at the supplied continuation cookie.
    pub fn read_directory(
        &mut self,
        file: Opened,
        offset: u64,
        limit: usize,
    ) -> Result<DirectoryBatch<'_>, u32> {
        self.read_packet(wire::TREADDIR, file, offset, limit)
            .map(|data| DirectoryBatch(Reader::new(data)))
    }

    pub(super) fn read_packet(
        &mut self,
        kind: u8,
        file: Opened,
        offset: u64,
        requested: usize,
    ) -> Result<&[u8], u32> {
        if self.state.msize == 0 {
            return Err(EPROTO);
        }
        let cap = requested.min(self.transfer_limit(file));
        if cap == 0 {
            return Ok(&[]);
        }
        let mut reply = self.request(kind, |out| {
            out.u32(file.fid.0)?;
            out.u64(offset)?;
            out.u32(cap as u32)
        })?;
        let count = reply.u32().ok_or(EPROTO)? as usize;
        let data = reply.take(count).ok_or(EPROTO)?;
        if count > cap || !reply.done() {
            return Err(EPROTO);
        }
        Ok(data)
    }

    pub(super) fn transfer_limit(&self, file: Opened) -> usize {
        Self::limit(self.state.msize, READ_HEADER, file.iounit)
    }

    fn limit(msize: usize, header: usize, iounit: u32) -> usize {
        let cap = msize.saturating_sub(header);
        if iounit == 0 { cap } else { cap.min(iounit as usize) }
    }

    pub fn clunk(&mut self, fid: Fid) -> Result<(), u32> {
        let reply = self.request(wire::TCLUNK, |out| out.u32(fid.0))?;
        if !reply.done() {
            return Err(EPROTO);
        }
        Ok(())
    }

    fn allocate(&mut self) -> Result<Fid, u32> {
        let fid = Fid(self.state.next_fid);
        self.state.next_fid = self.state.next_fid.checked_add(1).ok_or(EMFILE)?;
        Ok(fid)
    }

    fn request(
        &mut self,
        kind: u8,
        encode: impl FnOnce(&mut Writer<'_>) -> Option<()>,
    ) -> Result<Reader<'_>, u32> {
        let tag = self.state.tag;
        self.state.tag = (tag + 1) % NOTAG;
        self.exchange_frame(kind, tag, self.state.msize, encode)
    }

    fn exchange_frame(
        &mut self, kind: u8, tag: u16, limit: usize,
        encode: impl FnOnce(&mut Writer<'_>) -> Option<()>,
    ) -> Result<Reader<'_>, u32> {
        if limit < MIN_MSIZE {
            return Err(EPROTO);
        }
        let buffer = &mut self.buffer[..limit];
        let mut body = Writer::new(&mut buffer[HEADER..]);
        encode(&mut body).ok_or(EOVERFLOW)?;
        let size = body.len();
        let size = wire::header(buffer, kind, tag, size);
        let reply_len = self.exchange.exchange(buffer, size)?;
        let mut frame = Frame::decode(buffer.get(..reply_len).ok_or(EPROTO)?).ok_or(EPROTO)?;
        if frame.tag != tag {
            return Err(EPROTO);
        }
        if frame.kind == wire::RLERROR {
            let errno = frame.body.u32().ok_or(EPROTO)?;
            return Err(if errno != 0 && frame.body.done() {
                errno
            } else {
                EPROTO
            });
        }
        if frame.kind != kind + 1 {
            return Err(EPROTO);
        }
        Ok(frame.body)
    }
}

#[cfg(test)]
mod walk_tests {
    use super::*;
    use crate::EIO;

    #[test]
    fn walk_rejects_an_oversize_reply_before_sending() {
        let mut buffer = [0; MIN_MSIZE];
        let state = ClientState { msize: MIN_MSIZE, ..ClientState::NEW };
        let mut client = Client::with_state(&mut buffer, |_: &mut [u8], _: usize| Err(EIO), state);
        assert!(matches!(client.walk(Fid(0), &[b"a", b"b"]), Err(EOVERFLOW)));
        assert_eq!(client.state().next_fid, 0);
        assert!(matches!(client.walk(Fid(0), &[b"a"]), Err(EIO)));
    }
}
