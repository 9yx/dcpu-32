//! Collection negotiation, per-process capabilities and shared-page lifetime.
use dcpu32_os_abi::task_slot;
use crate::{
    EACCES, EAGAIN, EBADF, EBUSY, EINVAL, ENOENT, ENOSPC, EPIPE, SharedExtent, SharedRam,
    sysmem::{self, Constraints, Layout},
};

const SLOTS: usize = 8;
const BUDGET: u32 = 16 * 1024 * 1024;

struct Buffer {
    layout: Layout,
    ram: SharedRam,
}

#[derive(Clone, Copy)]
struct Invitation {
    pid: u32,
    writable: bool,
    joined: bool,
}

enum Participation {
    Private,
    Creator { agreed: Constraints, failure: Option<u32>, invitations: [Option<Invitation>; SLOTS - 1] },
    Member { collection: u32, writable: bool },
}

#[derive(Clone, Copy)]
enum Response {
    None,
    GroupId(u64),
    Layout(u64),
}

struct Lease {
    id: u32,
    owner: u32,
    usage: u32,
    opens: u32,
    buffer: Option<Buffer>,
    participation: Participation,
    response: Response,
}

pub(super) struct VideoBuffers {
    slots: [Option<Lease>; SLOTS],
    next_id: u32,
    allocate: fn(usize) -> Result<SharedRam, u32>,
}

impl VideoBuffers {
    pub(super) fn allocator(&self) -> fn(usize) -> Result<SharedRam, u32> {
        self.allocate
    }

    pub(super) const fn new(allocate: fn(usize) -> Result<SharedRam, u32>) -> Self {
        Self { slots: [const { None }; SLOTS], next_id: 1, allocate }
    }

    fn lease(&self, id: u32) -> Result<&Lease, u32> {
        self.slots.iter().flatten().find(|lease| lease.id == id).ok_or(ENOENT)
    }

    fn lease_mut(&mut self, id: u32) -> Result<&mut Lease, u32> {
        self.slots.iter_mut().flatten().find(|lease| lease.id == id).ok_or(ENOENT)
    }

    pub(super) fn open_control(&mut self, owner: u32, usage: u32) -> Result<u32, u32> {
        task_slot(owner).ok_or(EACCES)?;
        self.reclaim();
        let slot = self.slots.iter_mut().find(|slot| slot.is_none()).ok_or(ENOSPC)?;
        let id = self.next_id;
        self.next_id = id.checked_add(1).ok_or(ENOSPC)?;
        *slot = Some(Lease {
            id, owner, usage, opens: 0, buffer: None,
            participation: Participation::Private, response: Response::None,
        });
        Ok(id)
    }

    pub(super) fn create(&mut self, id: u32, request: &[u8], display: Option<Constraints>, gpu_allocate: Option<fn(usize) -> Result<SharedRam, u32>>) -> Result<(), u32> {
        let [usage] = sysmem::words(request.get(..4).ok_or(EINVAL)?)?;
        let request = constraints(&request[4..])?;
        let lease = self.lease(id)?;
        if lease.buffer.is_some() || !matches!(lease.participation, Participation::Private) {
            return Err(EBUSY);
        }
        let fixed = lease.usage;
        if usage != fixed {
            return Err(EACCES);
        }
        let gpu = usage == sysmem::GPU_SCANOUT;
        let layout = request.negotiate_limit(if usage == 0 { request } else { display.ok_or(ENOENT)? },
            if gpu { sysmem::GPU_MAX_BYTES } else { sysmem::MAX_COLLECTION_BYTES })?;
        let allocate = if gpu { gpu_allocate.ok_or(ENOENT)? } else { self.allocate };
        self.allocate_buffer(id, layout, allocate)?;
        self.lease_mut(id)?.response = Response::Layout(sysmem::CREATE_BYTES as u64);
        Ok(())
    }

    fn allocate_buffer(&mut self, id: u32, layout: Layout, allocate: fn(usize) -> Result<SharedRam, u32>) -> Result<(), u32> {
        let gpu = self.lease(id)?.usage == sysmem::GPU_SCANOUT;
        let used = self.slots.iter().flatten().filter(|lease| (lease.usage == sysmem::GPU_SCANOUT) == gpu).filter_map(|lease| lease.buffer.as_ref())
            .map(|buffer| buffer.layout.bytes).sum::<u32>();
        if layout.bytes > BUDGET - used {
            return Err(ENOSPC);
        }
        let ram = allocate(layout.bytes as usize)?;
        self.lease_mut(id)?.buffer = Some(Buffer { layout, ram });
        Ok(())
    }

    pub(super) fn group_command(&mut self, id: u32, offset: u64, packet: &[u8]) -> Result<(), u32> {
        let lease = self.lease(id)?;
        if lease.usage != 0 || lease.owner == 0 { return Err(EACCES); }
        let (&op, fields) = packet.split_first().ok_or(EINVAL)?;
        let reply_at = offset.checked_add(packet.len() as u64).ok_or(EINVAL)?;
        let response = match op {
            sysmem::BEGIN => {
                if offset != 0 || lease.buffer.is_some() || !matches!(lease.participation, Participation::Private) {
                    return Err(EBUSY);
                }
                let agreed = constraints(fields)?;
                agreed.negotiate(agreed)?;
                self.lease_mut(id)?.participation = Participation::Creator {
                    agreed, failure: None, invitations: [None; SLOTS - 1],
                };
                Response::GroupId(reply_at)
            }
            sysmem::INVITE => {
                let [pid, rights] = sysmem::words(fields)?;
                self.invite(id, pid, rights)?;
                Response::None
            }
            sysmem::JOIN => {
                if offset != 0 || lease.buffer.is_some() || !matches!(lease.participation, Participation::Private) {
                    return Err(EBUSY);
                }
                let [collection] = sysmem::words(fields.get(..4).ok_or(EINVAL)?)?;
                self.join(id, collection, constraints(&fields[4..])?)?;
                Response::None
            }
            sysmem::ALLOCATE if fields.is_empty() => {
                self.allocate_group(id)?;
                Response::None
            }
            sysmem::GET_INFO if fields.is_empty() => {
                let group = match lease.participation {
                    Participation::Private => return Err(EINVAL),
                    Participation::Member { collection, .. } => self.lease(collection)?,
                    Participation::Creator { .. } => lease,
                };
                if let Participation::Creator { failure: Some(error), .. } = group.participation { return Err(error); }
                if group.buffer.is_none() { return Err(EAGAIN); }
                Response::Layout(reply_at)
            }
            _ => return Err(EINVAL),
        };
        self.lease_mut(id)?.response = response;
        Ok(())
    }

    fn invite(&mut self, id: u32, pid: u32, rights: u32) -> Result<(), u32> {
        let lease = self.lease_mut(id)?;
        let Participation::Creator { invitations, failure, .. } = &mut lease.participation else { return Err(EACCES); };
        if let Some(error) = *failure { return Err(error); }
        if lease.buffer.is_some() { return Err(EBUSY); }
        if task_slot(pid).is_none() || lease.owner == pid || !matches!(rights, 1 | 3) { return Err(EINVAL); }
        if invitations.iter().flatten().any(|invite| invite.pid == pid) { return Err(EBUSY); }
        let slot = invitations.iter_mut().find(|i| i.is_none()).ok_or(ENOSPC)?;
        *slot = Some(Invitation { pid, writable: rights == 3, joined: false });
        Ok(())
    }

    fn join(&mut self, id: u32, collection: u32, demand: Constraints) -> Result<(), u32> {
        let owner = self.lease(id)?.owner;
        let group = self.lease_mut(collection)?;
        let Participation::Creator { agreed, invitations, failure } = &mut group.participation else { return Err(EACCES); };
        if group.owner == 0 || group.buffer.is_some() { return Err(EACCES); }
        let invitation = invitations.iter_mut().flatten().find(|i| i.pid == owner).ok_or(EACCES)?;
        if invitation.joined { return Err(EBUSY); }
        if let Some(error) = *failure { return Err(error); }
        let intersection = agreed.intersect(demand).and_then(|common| {
            common.negotiate(common)?;
            Ok(common)
        });
        *agreed = intersection.inspect_err(|error| *failure = Some(*error))?;
        invitation.joined = true;
        let writable = invitation.writable;
        self.lease_mut(id)?.participation = Participation::Member { collection, writable };
        Ok(())
    }

    fn allocate_group(&mut self, id: u32) -> Result<(), u32> {
        let lease = self.lease(id)?;
        let Participation::Creator { agreed, invitations, failure } = &lease.participation else { return Err(EACCES); };
        if let Some(error) = *failure { return Err(error); }
        if lease.buffer.is_some() { return Ok(()); }
        if invitations.iter().flatten().any(|i| !i.joined) { return Err(EAGAIN); }
        let layout = agreed.negotiate(*agreed)?;
        self.allocate_buffer(id, layout, self.allocate)
    }

    pub(super) fn info(&self, id: u32, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let mut bytes = [0; sysmem::INFO_BYTES];
        let (base, length) = match self.lease(id)?.response {
            Response::None => return Err(ENOENT),
            Response::GroupId(base) => {
                bytes[..4].copy_from_slice(&id.to_le_bytes());
                (base, 4)
            },
            Response::Layout(base) => {
                let layout = self.buffer(id)?.layout;
                sysmem::encode(&mut bytes, &[id, layout.format, layout.width, layout.height,
                    layout.count, layout.stride, layout.frame_bytes, layout.buffer_pitch, layout.bytes]);
                (base, bytes.len())
            },
        };
        let at = offset.checked_sub(base).ok_or(EINVAL)?.min(length as u64) as usize;
        let count = output.len().min(length - at);
        output[..count].copy_from_slice(&bytes[at..at + count]);
        Ok(count)
    }

    fn buffer(&self, id: u32) -> Result<&Buffer, u32> {
        let lease = self.lease(id)?;
        let storage = match lease.participation {
            Participation::Member { collection, .. } => self.lease(collection)?,
            _ => lease,
        };
        storage.buffer.as_ref().ok_or(ENOENT)
    }

    fn check_right(&self, id: u32, writable: bool) -> Result<(), u32> {
        if writable && matches!(self.lease(id)?.participation, Participation::Member { writable: false, .. }) {
            return Err(EACCES);
        }
        Ok(())
    }

    pub(super) fn size(&self, id: u32) -> Result<u32, u32> {
        Ok(self.buffer(id)?.layout.bytes)
    }

    pub(super) fn open_buffer(&mut self, id: u32, owner: u32, writable: bool) -> Result<(), u32> {
        let lease = self.lease(id)?;
        if lease.owner == 0 || lease.owner != owner {
            return Err(EACCES);
        }
        self.check_right(id, writable)?;
        self.buffer(id)?;
        let lease = self.lease_mut(id)?;
        lease.opens = lease.opens.checked_add(1).ok_or(ENOSPC)?;
        Ok(())
    }

    pub(super) fn extent_for(&self, id: u32, writable: bool) -> Result<SharedExtent, u32> {
        self.check_right(id, writable)?;
        let buffer = self.buffer(id)?;
        Ok(buffer.ram.extent(0, buffer.layout.bytes as usize))
    }

    pub(super) fn read(&self, id: u32, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let buffer = self.buffer(id)?;
        let size = buffer.layout.bytes as usize;
        let at = offset.min(size as u64) as usize;
        let count = output.len().min(size - at);
        buffer.ram.read(at, &mut output[..count]);
        Ok(count)
    }

    pub(super) fn write(&self, id: u32, offset: u64, input: &[u8]) -> Result<usize, u32> {
        self.check_right(id, true)?;
        let buffer = self.buffer(id)?;
        let size = buffer.layout.bytes as usize;
        let at = offset.min(size as u64) as usize;
        let count = input.len().min(size - at);
        if count == 0 && !input.is_empty() {
            return Err(ENOSPC);
        }
        buffer.ram.write(at, &input[..count]);
        Ok(count)
    }

    pub(super) fn frame(&self, id: u32, index: u32) -> Result<(&SharedRam, Layout, usize), u32> {
        if self.lease(id)?.usage == 0 {
            return Err(EACCES);
        }
        let buffer = self.buffer(id)?;
        if index >= buffer.layout.count {
            return Err(EBADF);
        }
        Ok((&buffer.ram, buffer.layout, (index * buffer.layout.buffer_pitch) as usize))
    }

    pub(super) fn pcm_period(
        &self, id: u32, packet: &[u8], submit: fn(&[u8]) -> Result<usize, u32>,
    ) -> Result<(), u32> {
        use crate::sysmem::{BYTES, PCM_PERIOD_MAX};
        if self.lease(id)?.owner == 0 { return Err(EACCES); }
        let [index, offset, len] = crate::sysmem::words(packet)?;
        let buffer = self.buffer(id)?;
        let layout = buffer.layout;
        if layout.format != BYTES || index >= layout.count || len == 0 || len as usize > PCM_PERIOD_MAX ||
            (offset | len) & 3 != 0 || offset.checked_add(len).filter(|&end| end <= layout.frame_bytes).is_none() {
            return Err(EINVAL);
        }
        let mut period = [0; PCM_PERIOD_MAX];
        let bytes = &mut period[..len as usize];
        buffer.ram.read((index * layout.buffer_pitch + offset) as usize, bytes);
        if submit(bytes)? != bytes.len() { return Err(crate::EIO); }
        Ok(())
    }

    pub(super) fn layer(&self, id: u32) -> Result<(u32, &SharedRam, Layout), u32> {
        let lease = self.lease(id)?;
        if lease.usage != 0 || lease.owner == 0 || !matches!(lease.participation, Participation::Private) {
            return Err(EACCES);
        }
        let buffer = self.buffer(id)?;
        Ok((lease.owner, &buffer.ram, buffer.layout))
    }

    pub(super) fn owner(&self, id: u32) -> Result<u32, u32> {
        let owner = self.lease(id)?.owner;
        if owner == 0 { Err(EACCES) } else { Ok(owner) }
    }

    pub(super) fn close(&mut self, id: u32, control: bool) {
        if let Ok(lease) = self.lease_mut(id) {
            if control {
                lease.owner = 0;
                let group_id = match lease.participation {
                    Participation::Private => None,
                    Participation::Creator { .. } => Some(id),
                    Participation::Member { collection, .. } => Some(collection),
                };
                if let Some(group) = group_id.and_then(|id| self.lease_mut(id).ok()) {
                    if group.buffer.is_none() {
                        if let Participation::Creator { failure, .. } = &mut group.participation {
                            failure.get_or_insert(EPIPE);
                        }
                    }
                }
            } else {
                lease.opens = lease.opens.saturating_sub(1);
            }
        }
        self.reclaim();
    }

    fn reclaim(&mut self) {
        // A participant's alias pins the shared backing even after its
        // creator has closed the control descriptor or exited.
        for slot in &mut self.slots {
            if slot.as_ref().is_some_and(|lease| lease.owner == 0 && lease.opens == 0
                && matches!(lease.participation, Participation::Member { .. })) {
                *slot = None;
            }
        }
        for index in 0..SLOTS {
            let Some(lease) = self.slots[index].as_ref() else { continue; };
            if lease.owner != 0 || lease.opens != 0 { continue; }
            let id = lease.id;
            if self.slots.iter().flatten().any(|l| matches!(l.participation,
                Participation::Member { collection, .. } if collection == id)) { continue; }
            let lease = self.slots[index].as_mut().unwrap();
            if lease.buffer.as_mut().is_none_or(|b| b.ram.release().is_ok()) {
                self.slots[index] = None;
            }
        }
    }
}

fn constraints(fields: &[u8]) -> Result<Constraints, u32> {
    let [w0, w1, h0, h1, c0, c1, formats, row_alignment] = sysmem::words(fields)?;
    Ok(Constraints { width: (w0, w1), height: (h0, h1), count: (c0, c1), formats, row_alignment })
}

#[cfg(all(test, not(target_arch = "dcpu32")))]
mod tests {
    use super::*;

    #[test]
    fn backing_is_private_to_the_owner_and_lives_until_last_buffer_close() {
        let mut service = VideoBuffers::new(SharedRam::allocate);
        let id = service.open_control(7, 0).unwrap();
        let mut request = [0; 36];
        sysmem::encode(&mut request, &[0, 64, 64, 32, 32, 2, 2, sysmem::NV12, 16]);
        assert_eq!(service.create(id, &request, None, None), Ok(()));
        assert_eq!(service.size(id), Ok(8192));
        assert_eq!(service.open_buffer(id, 8, false), Err(EACCES));
        assert_eq!(service.frame(id, 0).err(), Some(EACCES));
        assert_eq!(service.open_buffer(id, 7, false), Ok(()));
        service.close(id, true);
        assert_eq!(service.open_buffer(id, 7, false), Err(EACCES));
        let mut bytes = [255; 32];
        assert_eq!(service.read(id, 4096, &mut bytes), Ok(32));
        assert_eq!(bytes, [0; 32]);
        service.close(id, false);
        assert_eq!(service.size(id), Err(ENOENT));
    }

    fn command(store: &mut VideoBuffers, id: u32, op: u8, fields: &[u32]) -> Result<(), u32> {
        let mut packet = [0; 37];
        let n = 1 + 4 * fields.len();
        packet[0] = op;
        sysmem::encode(&mut packet[1..n], fields);
        store.group_command(id, 0, &packet[..n])
    }

    fn begin(store: &mut VideoBuffers, owner: u32) -> u32 {
        let id = store.open_control(owner, 0).unwrap();
        command(store, id, sysmem::BEGIN, &[1, 128 * 1024, 1, 1, 1, 8, sysmem::BYTES, 64]).unwrap();
        let mut name = [0; 4];
        assert_eq!(store.info(id, 33, &mut name[..2]), Ok(2));
        assert_eq!(store.info(id, 35, &mut name[2..]), Ok(2));
        assert_eq!(u32::from_le_bytes(name), id);
        id
    }

    fn join(store: &mut VideoBuffers, member: u32, group: u32, format: u32) -> Result<(), u32> {
        let width = if format == sysmem::BYTES { 65536 } else { 64 };
        command(store, member, sysmem::JOIN, &[group, width, width, 1, 1, 4, 4, format, 4096])
    }

    #[test]
    fn pcm_submission_validates_the_frame_and_retries_backpressure() {
        let mut service = VideoBuffers::new(SharedRam::allocate);
        let id = service.open_control(7, 0).unwrap();
        let mut request = [0; 36];
        sysmem::encode(&mut request, &[0, 12, 12, 1, 1, 2, 2, sysmem::BYTES, 1]);
        service.create(id, &request, None, None).unwrap();
        service.write(id, 4096 + 4, &[4,3,2,1]).unwrap();
        let mut packet = [0; 12];
        for fields in [[2,0,4], [1,2,4], [1,12,4], [1,u32::MAX-3,8], [0,0,0]] {
            sysmem::encode(&mut packet, &fields);
            assert_eq!(service.pcm_period(id, &packet, |_| panic!("invalid PCM")), Err(EINVAL));
        }
        sysmem::encode(&mut packet, &[1,4,4]);
        assert_eq!(service.pcm_period(id, &packet, |_| Err(EAGAIN)), Err(EAGAIN));
        service.pcm_period(id, &packet, |b| { assert_eq!(b,[4,3,2,1]); Ok(b.len()) }).unwrap();
        service.close(id,true);
    }

    #[test]
    fn read_only_participant_keeps_four_shared_pagesets_after_creator_exit() {
        let mut store = VideoBuffers::new(SharedRam::allocate);
        let group = begin(&mut store, 6);
        let reader = store.open_control(7, 0).unwrap();
        let impostor = store.open_control(7 + dcpu32_os_abi::MAX_TASKS as u32, 0).unwrap();
        command(&mut store, group, sysmem::INVITE, &[7, 1]).unwrap();
        assert_eq!(command(&mut store, group, sysmem::ALLOCATE, &[]), Err(EAGAIN));
        assert_eq!(join(&mut store, impostor, group, sysmem::XRGB8888), Err(EACCES));
        join(&mut store, reader, group, sysmem::BYTES).unwrap();
        assert_eq!(command(&mut store, reader, sysmem::ALLOCATE, &[]), Err(EACCES));
        command(&mut store, group, sysmem::ALLOCATE, &[]).unwrap();
        command(&mut store, group, sysmem::ALLOCATE, &[]).unwrap();
        assert_eq!(store.size(reader), Ok(4 * 65536));
        assert_eq!(store.open_buffer(group, 7, false), Err(EACCES));
        assert_eq!(store.open_buffer(reader, 7, true), Err(EACCES));
        assert_eq!(store.extent_for(reader, true), Err(EACCES));
        assert_eq!(store.write(reader, 0, b"x"), Err(EACCES));
        store.open_buffer(reader, 7, false).unwrap();
        assert_eq!(store.extent_for(reader, false), store.extent_for(group, true));
        assert_eq!(store.write(group, 3 * 65536, b"mail"), Ok(4));
        store.close(group, true);
        command(&mut store, reader, sysmem::GET_INFO, &[]).unwrap();
        let mut layout = [0; sysmem::INFO_BYTES];
        store.info(reader, 1, &mut layout).unwrap();
        let words: [u32; 9] = sysmem::words(&layout).unwrap();
        assert_eq!(words, [reader, sysmem::BYTES, 65536, 1, 4, 65536, 65536, 65536, 262144]);
        store.close(reader, true);
        let mut received = [0; 4];
        store.read(reader, 3 * 65536, &mut received).unwrap();
        assert_eq!(&received, b"mail");
        store.close(reader, false);
        assert_eq!(store.size(group), Err(ENOENT));
        assert_eq!(store.size(reader), Err(ENOENT));
        store.close(impostor, true);
    }

    #[test]
    fn incompatible_or_departed_peer_propagates_a_terminal_error() {
        for (incompatible, error) in [(true, EINVAL), (false, EPIPE)] {
            let mut store = VideoBuffers::new(SharedRam::allocate);
            let group = begin(&mut store, 6);
            let observer = store.open_control(8, 0).unwrap();
            let peer = store.open_control(7, 0).unwrap();
            command(&mut store, group, sysmem::INVITE, &[7, 3]).unwrap();
            command(&mut store, group, sysmem::INVITE, &[8, 3]).unwrap();
            join(&mut store, observer, group, sysmem::BYTES).unwrap();
            if incompatible {
                assert_eq!(join(&mut store, peer, group, sysmem::MONO1), Err(EINVAL));
            } else {
                join(&mut store, peer, group, sysmem::BYTES).unwrap();
            }
            store.close(peer, true);
            assert_eq!(command(&mut store, group, sysmem::ALLOCATE, &[]), Err(error));
            assert_eq!(command(&mut store, observer, sysmem::GET_INFO, &[]), Err(error));
            store.close(group, true);
            assert_eq!(command(&mut store, observer, sysmem::GET_INFO, &[]), Err(error));
            store.close(observer, true);
            assert!(store.slots.iter().all(Option::is_none));
        }
    }

    #[test]
    fn image_collection_accepts_a_writable_participant() {
        let mut store = VideoBuffers::new(SharedRam::allocate);
        let group = store.open_control(6, 0).unwrap();
        command(&mut store, group, sysmem::BEGIN,
            &[64, 128, 16, 64, 1, 4, sysmem::MONO1 | sysmem::XRGB8888, 1]).unwrap();
        command(&mut store, group, sysmem::INVITE, &[7, 3]).unwrap();
        let peer = store.open_control(7, 0).unwrap();
        command(&mut store, peer, sysmem::JOIN, &[group, 128, 128, 64, 64, 2, 2, sysmem::XRGB8888, 64]).unwrap();
        command(&mut store, group, sysmem::ALLOCATE, &[]).unwrap();
        assert_eq!(store.buffer(peer).unwrap().layout.format, sysmem::XRGB8888);
        store.open_buffer(peer, 7, true).unwrap();
        store.write(peer, 0, b"rgb!").unwrap();
        let mut received = [0; 4];
        store.read(group, 0, &mut received).unwrap();
        assert_eq!(&received, b"rgb!");
        store.close(peer, false);
        store.close(peer, true);
        store.close(group, true);
        assert!(store.slots.iter().all(Option::is_none));
    }

}
