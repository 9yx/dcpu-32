//! Virtual-memory operations and the reserved user address range.

pub const MAP: u32 = 43;
pub const UNMAP: u32 = 44;
pub const PROTECT: u32 = 45;
/// POSIX service or enabled graphics service only. B is a nonzero page-multiple byte length.
/// A, C, X and Y must be zero. Returns a read/write virtual address in B
/// backed by shared, zeroed, physically contiguous ordinary RAM.
pub const ALLOC_CONTIGUOUS: u32 = 282;
/// POSIX service only. B is a borrowed mapping lease and C is the first
/// page offset within its backing object. Returns the occupied-page bitmap
/// for the next 64 pages in B/C, low word first.
pub const BORROWED_PAGE_USAGE: u32 = 283;
/// POSIX service only. A is its current caller, B is the queried virtual
/// address, C is the byte limit, and X/Y identify the backing object's
/// permitted leases. Returns the originating lease, backing offset, and
/// contiguous mapped length in B, C and X respectively.
pub const BORROWED_REGION_CALLER: u32 = 284;
/// Publish prepared private pages in the calling task. A is the staging
/// address, B the length, C the protection, X the copied byte count, and Y
/// the fixed destination or zero to publish in place.
pub const PUBLISH_PRIVATE: u32 = 71;
/// POSIX service operation for its current caller. A is the caller PID.
/// B combines the aligned staging address and protection. C is length,
/// X is the byte count read, and Y combines the aligned destination
/// (zero to publish in place) and the mapping lease.
pub const PUBLISH_FILE_CALLER: u32 = 72;
/// Map pages of a read-only object for the current POSIX caller. A contains
/// the caller PID and B points to SharedMapping in the service's address space.
pub const MAP_SHARED_CALLER: u32 = 73;
/// Alias shared anonymous frames owned by a filesystem service for the
/// current POSIX caller. A is the caller PID, B points to SharedMapping,
/// C selects the source endpoint and X supplies the maximum write permission
/// (zero or PROT_WRITE). SharedMapping.staging is the source virtual address.
/// The byte count describes the accessible prefix and offset is its file offset.
/// The final partial page is zeroed beyond the prefix and its source must be writable.
/// Y is zero, BORROW_KEEP_AVAILABLE for pool pages that should stay
/// available, or BORROW_SELECTED_PAGES for a bitmap of pool pages instead
/// of a byte offset. The pool owner is the POSIX or enabled graphics service.
pub const BORROW_SHARED_CALLER: u32 = 74;
pub const BORROW_KEEP_AVAILABLE: u32 = 1;
/// SharedMapping.staging is the pool base, request.offset is the page
/// bitmap, and bytes is the page-rounded length of the requested mapping.
pub const BORROW_SELECTED_PAGES: u32 = 2;
/// Read the service-owned shared file leases intersecting the current POSIX
/// caller's mapped range. A is the caller PID, B the address, C the length.
/// X is one to start a new write epoch, or zero to only inspect the range.
/// Y is one to reject locked mappings before MS_INVALIDATE, or zero.
/// The reply returns the lease bitmap in B/C and pending write times in X/Y.
pub const SHARED_LEASES_CALLER: u32 = 75;
/// Acknowledge completed writes from the POSIX service.
/// The low and high halves of the completed lease bitmap are in B and C.
pub const ACK_MAPPED_WRITE_TIMES: u32 = 76;
/// Collect pending timestamps for leases whose last page was released.
/// The POSIX service sends the release bitmap in B/C and receives the
/// subset needing a timestamp update in B/C.
pub const RELEASED_WRITE_TIMES: u32 = 77;
/// Start a new write period for the POSIX service. A zero B/C mask selects
/// active mappings. A nonzero mask selects the given leases, including a
/// released lease whose file is still retained. Return pending writes in B/C.
/// X selects the query. A zero X begins a write period. With
/// QUERY_WRITE_CAPABLE_LEASES, B/C select leases and the reply reports those
/// for which an existing shared mapping may acquire write permission.
pub const ACTIVE_WRITE_TIMES: u32 = 78;
pub const QUERY_WRITE_CAPABLE_LEASES: u32 = 1;
/// Read the byte interval awaiting acknowledgment for the lease in B.
/// Only the POSIX service may call this. Returns start and exclusive end in B/C.
pub const MAPPED_WRITE_RANGE: u32 = 79;
/// Validate a memory hint in the caller's address space. A is the address,
/// B is the length in bytes, and C selects a POSIX_MADV_* hint.
pub const ADVISE: u32 = 84;
/// Share anonymous pages owned by the POSIX service with its current caller.
/// A is the caller PID. B is the service address, C is a page-multiple length,
/// X is the destination or zero to choose one, and Y is PROT_READ or
/// PROT_READ | PROT_WRITE. The destination must be empty.
pub const ALIAS_ANONYMOUS_CALLER: u32 = 86;
/// Remove a contiguous anonymous alias from the current POSIX caller.
/// A is the caller PID, B is the alias start, C is its page-multiple length.
/// X and Y must be zero.
pub const DETACH_ANONYMOUS_CALLER: u32 = 87;

/// Graphics service only. A is the physical address, B the byte length.
/// Returns the new read/write virtual mapping in B.
pub const DMA_MAP: u32 = 118;
/// Board DMA aperture for the user-mode graphics driver. Queue and scanout pages
/// are mapped separately so an application can never modify command descriptors.
pub const GPU_DMA_START: u32 = 0x0300_0000;
/// The first page is private queue memory. Only subsequent pages may be lent to clients.
pub const GPU_FRAME_START: u32 = GPU_DMA_START + PAGE_SIZE;
pub const GPU_DMA_END: u32 = 0x0400_0000;
pub const GPU_MMIO: u32 = 0xffff_8000;
pub const BLK_MMIO: u32 = 0xffff_9000;
pub const BLK_DMA_START: u32 = 0x02c0_0000;
pub const BLK_DMA_END: u32 = BLK_DMA_START + 256 * 1024;
pub const INPUT_MMIO: u32 = 0xffff_a000;
pub const INPUT_DMA_START: u32 = 0x02c4_0000;
pub const INPUT_DMA_END: u32 = INPUT_DMA_START + 256 * 1024;
pub const SND_MMIO: u32 = 0xffff_b000;
pub const SND_DMA_START: u32 = 0x02c8_0000;
pub const SND_DMA_END: u32 = SND_DMA_START + 256 * 1024;
pub const P9_MMIO: u32 = 0xffff_c000;
pub const P9_DMA_START: u32 = 0x02cc_0000;
pub const P9_DMA_END: u32 = P9_DMA_START + 256 * 1024;
pub const NET_MMIO: u32 = 0xffff_d000;
pub const NET_DMA_START: u32 = 0x02d0_0000;
pub const NET_DMA_END: u32 = NET_DMA_START + 256 * 1024;
/// (configuration page, inclusive DMA start, exclusive DMA end).
pub const VIRTIO_WINDOWS: [(u32, u32, u32); 6] = [
    (GPU_MMIO, GPU_DMA_START, GPU_DMA_END),
    (BLK_MMIO, BLK_DMA_START, BLK_DMA_END),
    (INPUT_MMIO, INPUT_DMA_START, INPUT_DMA_END),
    (SND_MMIO, SND_DMA_START, SND_DMA_END),
    (P9_MMIO, P9_DMA_START, P9_DMA_END),
    (NET_MMIO, NET_DMA_START, NET_DMA_END),
];
/// A is the range address, B the byte length, C the MCL_* flags, and X the operation.
pub const MEMORY_LOCK: u32 = 103;
pub const LOCK_RANGE: u32 = 0;
pub const UNLOCK_RANGE: u32 = 1;
pub const LOCK_PROCESS: u32 = 2;
pub const UNLOCK_PROCESS: u32 = 3;
pub const MCL_CURRENT: u32 = 1;
pub const MCL_FUTURE: u32 = 2;

pub const FILE_MAPPING_SLOTS: usize = 64;
/// Shared RAM objects need lifetime tracking without file writeback.
pub const VOLATILE_MAPPING_SLOTS: usize = 256;
pub const MAPPING_SLOTS: usize = FILE_MAPPING_SLOTS + VOLATILE_MAPPING_SLOTS;
pub const MAPPING_BANKS: usize = MAPPING_SLOTS.div_ceil(u64::BITS as usize);

#[derive(Clone, Copy)]
pub struct PreparedMapping {
    pub address: u32,
    pub length: u32,
    pub protection: u32,
    pub copied: u32,
    pub destination: u32,
    pub offset: u64,
}

impl PreparedMapping {
    pub const BYTES: usize = 28;

    pub fn to_bytes(self) -> [u8; Self::BYTES] {
        [self.address, self.length, self.protection, self.copied, self.destination, self.offset as u32, (self.offset >> 32) as u32]
            .map(u32::to_le_bytes).as_flattened().try_into().expect("seven VM words")
    }

    pub fn from_bytes(bytes: [u8; Self::BYTES]) -> Self {
        let words: &[[u8; 4]; 7] = bytes.as_chunks::<4>().0.try_into().expect("seven VM words");
        let [address, length, protection, copied, destination, low, high] = words.map(u32::from_le_bytes);
        Self { address, length, protection, copied, destination, offset: u64::from(low) | u64::from(high) << 32 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SharedMapRequest {
    pub address: u32,
    pub length: u32,
    pub protection: u32,
    pub flags: u32,
    pub offset: u64,
}

impl SharedMapRequest {
    pub const BYTES: usize = 24;

    pub fn to_bytes(self) -> [u8; Self::BYTES] {
        [
            self.address, self.length, self.protection, self.flags,
            self.offset as u32, (self.offset >> 32) as u32,
        ].map(u32::to_le_bytes).as_flattened().try_into().expect("six VM words")
    }

    pub fn from_bytes(bytes: [u8; Self::BYTES]) -> Self {
        let words: &[[u8; 4]; 6] = bytes.as_chunks::<4>().0.try_into().expect("six VM words");
        let [address, length, protection, flags, low, high] = words.map(u32::from_le_bytes);
        Self { address, length, protection, flags, offset: u64::from(low) | (u64::from(high) << 32) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SharedMapping {
    pub request: SharedMapRequest,
    pub lease: u32,
    pub bytes: u32,
    /// Zero requests only resident pages. Otherwise this is the service's
    /// private, writable staging window for the initialized bytes.
    pub staging: u32,
}

impl SharedMapping {
    pub const BYTES: usize = SharedMapRequest::BYTES + 12;

    pub fn to_bytes(self) -> [u8; Self::BYTES] {
        let mut bytes = [0; Self::BYTES];
        let (request, backing) = bytes.split_at_mut(SharedMapRequest::BYTES);
        request.copy_from_slice(&self.request.to_bytes());
        backing.copy_from_slice([self.lease, self.bytes, self.staging].map(u32::to_le_bytes).as_flattened());
        bytes
    }

    pub fn from_bytes(bytes: [u8; Self::BYTES]) -> Self {
        let (request, backing) = bytes.split_at(SharedMapRequest::BYTES);
        let words: &[[u8; 4]; 3] = backing.as_chunks::<4>().0.try_into().expect("three VM words");
        let [lease, bytes, staging] = words.map(u32::from_le_bytes);
        Self { request: SharedMapRequest::from_bytes(request.try_into().unwrap()), lease, bytes, staging }
    }
}

pub const PAGE_SIZE: u32 = 4096;
pub const START: u32 = 0x4000_0000;
pub const END: u32 = 0x6000_0000;

pub const PROT_NONE: u32 = 0;
pub const PROT_READ: u32 = 1;
pub const PROT_WRITE: u32 = 2;
pub const PROT_EXEC: u32 = 4;

pub const MS_ASYNC: u32 = 1;
pub const MS_INVALIDATE: u32 = 2;
pub const MS_SYNC: u32 = 4;

pub const POSIX_MADV_NORMAL: u32 = 0;
pub const POSIX_MADV_RANDOM: u32 = 1;
pub const POSIX_MADV_SEQUENTIAL: u32 = 2;
pub const POSIX_MADV_WILLNEED: u32 = 3;
pub const POSIX_MADV_DONTNEED: u32 = 4;

pub const POSIX_TYPED_MEM_ALLOCATE: u32 = 1;
pub const POSIX_TYPED_MEM_ALLOCATE_CONTIG: u32 = 2;
pub const POSIX_TYPED_MEM_MAP_ALLOCATABLE: u32 = 4;

pub const MAP_SHARED: u32 = 1;
pub const MAP_PRIVATE: u32 = 2;
pub const MAP_FIXED: u32 = 0x10;
pub const MAP_ANONYMOUS: u32 = 0x20;
