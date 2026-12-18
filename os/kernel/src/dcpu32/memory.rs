//! Physical memory adapter. Each address space owns its page tables and
//! holds references to their frames in the free RAM pool.
#[path = "exec.rs"]
mod exec;
mod anonymous;
mod frames;

use crate::scheduler::{BufferCopy, BufferOperation, ExecImage, ExecRequest, VectorCopy};
use core::{ptr, slice};
use dcpu32_os_abi::{vm, ARCHIVE_FRAME_MAX, EXEC_ARG_MAX, IO_GRANT_SPANS_MAX, RLIM_INFINITY};
use frames::FramePool;

const PAGE: u32 = vm::PAGE_SIZE;
const _: () = assert!(ARCHIVE_FRAME_MAX <= 2 * PAGE as usize);
const ENTRIES: u32 = PAGE / 4;
const FRAME: u32 = !(PAGE - 1);
// A reserved, non-present PTE. Bits 1-3 retain the access rights, and the
// unused physical-page field holds the lease number.
const FILE_END: u32 = 0x30;
// A shared mapping can name the same file at unrelated addresses and offsets.
// Its non-present entries reference one metadata frame for the whole EOF tail.
const EOF_EXTENT: u32 = 0x40;

fn file_end(pte: u32) -> bool {
    pte & (!FRAME & !(0x0e | EOF_EXTENT)) == FILE_END
}

fn resident_pte(pte: u32) -> bool {
    matches!(pte & !FRAME, 0x11 | 0x13 | 0x17 | 0x19 | 0x1b)
}

pub enum UserPage {
    Unmapped,
    Present,
    FileEnd(u32),
}
const ENOMEM: u32 = 12;
const EINVAL: u32 = 22;
const EFAULT: u32 = 14;
const EAGAIN: u32 = 11;
// Dispatch uses the root page number as a 16-bit ASID.
const ASID_LIMIT: u32 = PAGE * (1 << 16);

/// Software metadata for each alias of a service-owned frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct PageGrant(u32);

const _: () = assert!(PageGrant::FILE_PAGE_SHIFT + u16::BITS < u32::BITS);
const _: () = assert!(vm::MAPPING_SLOTS as u32 <= PageGrant::LEASE + 1);

impl PageGrant {
    const LEASE_BITS: u32 = 9;
    const LEASE: u32 = (1 << Self::LEASE_BITS) - 1;
    const READ_ONLY: u32 = 1 << Self::LEASE_BITS;
    const MAY_WRITE: u32 = 2 << Self::LEASE_BITS;
    const WANTS_WRITE: u32 = Self::READ_ONLY | Self::MAY_WRITE;
    const RIGHTS: u32 = Self::WANTS_WRITE;
    const FILE_PAGE_SHIFT: u32 = Self::LEASE_BITS + 2;
    const KEEP_AVAILABLE: u32 = 1 << 31;
    // Tags with no file rights bits are reserved for anonymous aliases.
    const ALIAS_READ_ONLY: u32 = 1;
    const ALIAS_READ_WRITE: u32 = 2;

    fn new(lease: u32, writable: bool, file_page: u32) -> Self {
        debug_assert!((1..=Self::LEASE + 1).contains(&lease));
        debug_assert!(file_page <= u16::MAX as u32);
        Self((file_page << Self::FILE_PAGE_SHIFT) | (lease - 1)
            | if writable { Self::MAY_WRITE } else { Self::READ_ONLY })
    }

    fn lease(self) -> u32 {
        if self.0 & Self::RIGHTS == 0 { 0 } else { (self.0 & Self::LEASE) + 1 }
    }

    fn anonymous_alias(writable: bool) -> Self {
        Self(if writable { Self::ALIAS_READ_WRITE } else { Self::ALIAS_READ_ONLY })
    }

    fn is_anonymous_alias(self) -> bool {
        matches!(self.0, Self::ALIAS_READ_ONLY | Self::ALIAS_READ_WRITE)
    }

    fn read_only(self) -> bool {
        self.0 & Self::RIGHTS == Self::READ_ONLY || self.0 == Self::ALIAS_READ_ONLY
    }

    fn wants_write(self) -> bool {
        self.0 & Self::RIGHTS == Self::WANTS_WRITE
    }

    fn with_write(self, requested: bool) -> Self {
        if self.lease() == 0 || self.read_only() {
            return self;
        }
        Self(self.0 & !Self::RIGHTS | if requested { Self::WANTS_WRITE } else { Self::MAY_WRITE })
    }

    fn lease_bit(self) -> u64 {
        let lease = self.lease();
        if (1..=vm::FILE_MAPPING_SLOTS as u32).contains(&lease) { 1 << (lease - 1) } else { 0 }
    }

    fn file_offset(self) -> u32 {
        ((self.0 & !Self::KEEP_AVAILABLE) >> Self::FILE_PAGE_SHIFT) * PAGE
    }

    fn keep_available(self) -> Self {
        Self(self.0 | Self::KEEP_AVAILABLE)
    }

    fn reserves_page(self) -> bool {
        self.0 & Self::KEEP_AVAILABLE == 0
    }
}

pub struct ForkMemory {
    lower: u32,
    limit: u32,
    frames: FramePool,
}

impl ForkMemory {
    pub const fn new() -> Self {
        Self {
            lower: 0,
            limit: 0,
            frames: FramePool::new(),
        }
    }

    pub fn configure(&mut self, lower: u32, ram: u32) {
        self.lower = lower;
        self.limit = ram.min(ASID_LIMIT) & FRAME;
        self.frames.configure(lower, self.limit);
    }

    pub fn set_charge_group(&mut self, group:u8){self.frames.set_charge_group(group);}

    pub fn reserve_dma(&mut self, device: usize) -> Result<(), u32> {
        self.frames.reserve_dma(device)
    }

    /// The scheduler supplies an existing trusted root.
    /// Private pages are copied, and shared pages keep their backing frames.
    pub fn clone_process(&mut self, parent_root: u32) -> Result<u32, u32> {
        // In supervisor mode addresses are physical. Interrupts are disabled
        // until dispatch, so the validated page tables cannot change underneath us.
        let root = unsafe { self.clone_in(0, parent_root)? };
        publish_code(root);
        Ok(root)
    }

    pub fn prepare_exec(&mut self, request: ExecRequest) -> Result<ExecImage, u32> {
        let image = unsafe { self.prepare_exec_in(0, request)? };
        publish_code(image.root);
        Ok(image)
    }

    /// Release a root after the scheduler has ended its last use.
    pub fn release_address_space(&mut self, root: u32) {
        unsafe { self.release_process_in(0, root) };
    }

    pub fn take_released_mappings(&mut self, bank: usize) -> u64 {
        self.frames.take_released_leases(bank)
    }

    pub fn take_mapped_write_notice(&mut self) -> bool {
        self.frames.take_mapped_write_notice()
    }

    // The root and its tables belong exclusively to this address space.
    unsafe fn release_process_in(&mut self, base: usize, root: u32) {
        let ram = Ram { base, limit: self.limit };
        for index in 0..ENTRIES {
            let table = unsafe { ram.word(root + index * 4).read() } & FRAME;
            if table != 0 {
                let grants = self.frames.grant_table(table);
                for page in 0..ENTRIES {
                    let pte = unsafe { ram.word(table + page * 4).read() };
                    self.frames.release_entry(pte, ram.grant(grants, page));
                }
                self.frames.release_table(table);
            }
        }
        self.frames.set_future_locks(root, false);
        self.frames.release(root);
    }

    pub fn copy_ipc(&mut self, operation: BufferOperation<'_>) -> Result<(), u32> {
        // The kernel owns both mappings and dispatches no other task during a copy.
        let ram = Ram { base: 0, limit: self.limit };
        match operation {
            BufferOperation::Copy(request) => unsafe { self.copy_to_caller_in(0, request) },
            BufferOperation::ReadUser { root, address, output } => ram.copy_user(root, address, output),
            BufferOperation::ResolveFutex { root, address, expected, physical } => {
                *physical = ram.checked_word(root, address, expected, None)?;
                Ok(())
            }
            BufferOperation::ResolveWord { root, address, expected, physical } => {
                *physical = ram.resolve_word(root, address, expected, &self.frames)?;
                Ok(())
            }
            BufferOperation::CheckWordAlias { root, address_hint, physical } =>
                ram.check_word_alias(root, address_hint, physical, &self.frames),
            BufferOperation::ReleaseWord { root, address, expected, replacement, physical } => {
                // This entire compare, store and scheduler wake runs in the same trap.
                *physical = ram.resolve_word(root, address, Some(expected), &self.frames)?;
                self.write_user(root, address, &replacement.to_le_bytes())
            }
            BufferOperation::WriteUser { root, address, bytes } => self.write_user(root, address, bytes),
            BufferOperation::NextUserMap { root, page, output } => {
                *output = ram.next_user_map(root, page, &self.frames)?;
                Ok(())
            }
            BufferOperation::CgroupMemory{op,slot,parent,arg,output}=>{*output=self.frames.cgroup_memory(op,slot,parent,arg)?;Ok(())},
            BufferOperation::MemoryPages(output) => {
                *output = self.frames.memory_pages();
                Ok(())
            }
            BufferOperation::ProcessPageCounts { root, output } => {
                *output = ram.user_page_counts(root)?;
                Ok(())
            }
            BufferOperation::CountUserPages { root, output } => {
                *output = ram.user_page_counts(root)?[0];
                Ok(())
            }
            BufferOperation::SharedMappingLeases { root, address, length, invalidate, output } => {
                *output = self.shared_leases_in(ram, root, address, length, invalidate)?;
                Ok(())
            }
            BufferOperation::WritableMappingLeases { leases, roots, output } => {
                *output = self.writable_mapping_leases(ram, leases, roots);
                Ok(())
            }
            BufferOperation::BorrowedPageUsage { lease, first, roots, output } => {
                *output = self.borrowed_page_usage(ram, lease, first, roots)?;
                Ok(())
            }
            BufferOperation::BorrowedRegion { root, address, length, leases, output } => {
                *output = self.borrowed_region(ram, root, address, length, leases)?;
                Ok(())
            }
            BufferOperation::BeginMappedWriteSync { leases, roots, output } => {
                *output = self.begin_write_sync_in(0, leases, roots);
                Ok(())
            }
            BufferOperation::BeginReleasedWriteSync { leases, output } => {
                *output = self.frames.begin_released_write_sync(leases)?;
                Ok(())
            }
            BufferOperation::BeginActiveWriteSync { roots, output } => {
                *output = self.begin_write_sync_in(0, self.frames.active_write_leases(), roots);
                Ok(())
            }
            BufferOperation::AcknowledgeMappedWriteTimes { leases } => {
                self.frames.acknowledge_write_times(leases);
                Ok(())
            }
            BufferOperation::MappedWriteRange { lease, output } => {
                *output = self.frames.pending_write_range(lease)?;
                Ok(())
            }
            BufferOperation::Describe { root, address, spans } => {
                if address == 0 {
                    return Err(EFAULT);
                }
                let mut bytes = [0; IO_GRANT_SPANS_MAX * 8];
                ram.copy_user(root, address, &mut bytes[..spans.len() * 8])?;
                for (span, entry) in spans.iter_mut().zip(bytes.chunks_exact(8)) {
                    span.address = u32::from_le_bytes(entry[..4].try_into().unwrap());
                    span.length = u32::from_le_bytes(entry[4..].try_into().unwrap());
                }
                Ok(())
            }
            BufferOperation::Vector(request) => unsafe { self.copy_vector_in(0, request) },
        }
    }

    pub fn write_user(&mut self, root: u32, address: u32, bytes: &[u8]) -> Result<(), u32> {
        self.write_user_in(0, root, address, bytes)
    }

    fn write_user_in(&mut self, base: usize, root: u32, address: u32, bytes: &[u8]) -> Result<(), u32> {
        let ram = Ram { base, limit: self.limit };
        if bytes.len() > ARCHIVE_FRAME_MAX {
            // Validate every page before copying a process status snapshot.
            let length = u32::try_from(bytes.len()).map_err(|_| EFAULT)?;
            ram.validate_span(root, address, length, Some(&self.frames))?;
            for (index, chunk) in bytes.chunks(PAGE as usize).enumerate() {
                let offset = index as u32 * PAGE;
                let written = ram.write_user(root, address + offset, chunk, &self.frames)?;
                self.frames.note_mapped_writes(written);
            }
            return Ok(());
        }
        let written = ram.write_user(root, address, bytes, &self.frames)?;
        self.frames.note_mapped_writes(written);
        Ok(())
    }

    pub fn user_page(&self, root: u32, address: u32) -> UserPage {
        let ram = Ram { base: 0, limit: self.limit };
        ram.user_page(root, address)
    }

    // Safety: base + each physical frame below limit is backed by board RAM.
    unsafe fn copy_to_caller_in(&mut self, base: usize, request: BufferCopy) -> Result<(), u32> {
        let ram = Ram { base, limit: self.limit };
        let plan = ram.copy_plan(request, &self.frames)?;
        unsafe { plan.copy(&ram) };
        self.frames.note_mapped_writes(plan.destination.mapped_writes);
        Ok(())
    }

    // Safety: base + each physical frame below limit is backed by board RAM.
    unsafe fn copy_vector_in(&mut self, base: usize, request: VectorCopy<'_>) -> Result<(), u32> {
        let ram = Ram { base, limit: self.limit };
        let mut offset = request.offset;
        let mut done = 0;
        let mut plans = [const { None }; IO_GRANT_SPANS_MAX];
        for (span, plan) in request.spans.iter().zip(&mut plans) {
            if offset >= span.length {
                offset -= span.length;
                continue;
            }
            let length = (span.length - offset).min(request.count - done);
            let client = (request.client_root, span.address.checked_add(offset).ok_or(EFAULT)?);
            let service = (request.service_root, request.service_address.checked_add(done).ok_or(EFAULT)?);
            let (source, destination) = if request.to_client { (service, client) } else { (client, service) };
            *plan = Some(ram.copy_plan(BufferCopy {
                source_root: source.0, source: source.1,
                destination_root: destination.0, destination: destination.1, len: length,
            }, &self.frames)?);
            done += length;
            if done == request.count {
                break;
            }
            offset = 0;
        }
        if done != request.count {
            return Err(EFAULT);
        }
        // Resolve every window in the requested prefix before changing bytes.
        for plan in plans.into_iter().flatten() {
            unsafe { plan.copy(&ram) };
            self.frames.note_mapped_writes(plan.destination.mapped_writes);
        }
        Ok(())
    }

    // Safety: base + each physical frame below limit is backed by board RAM.
    unsafe fn prepare_exec_in(
        &mut self,
        base: usize,
        request: ExecRequest,
    ) -> Result<ExecImage, u32> {
        let mut arg_bytes = [0; EXEC_ARG_MAX];
        let args = arg_bytes
            .get_mut(..request.args_len as usize)
            .ok_or(exec::E2BIG)?;
        let ram = Ram {
            base,
            limit: self.limit,
        };
        // Only the boot POSIX service can submit EXEC_CALLER. No task runs
        // while the image is copied. Arguments still come from boot RAM.
        let boot = Ram { base, limit: self.lower };
        boot.frame(request.server_root)?;
        let source_limit = if (vm::START..vm::END).contains(&request.image) {
            ram.validate_exec_staging(request.server_root, request.image, request.image_len, &self.frames)?;
            self.limit
        } else {
            boot.validate_span(request.server_root, request.image, request.image_len, None)?;
            self.lower
        };
        let source = Ram { base, limit: source_limit };
        boot.copy_user(request.server_root, request.args, args)?;
        let root = self.frames.take()?;
        unsafe { ptr::write_bytes(ram.word(root), 0, ENTRIES as usize) };
        let result = exec::load(
            request.image_len,
            |offset, output| source.copy_user(
                request.server_root, request.image.checked_add(offset).ok_or(EFAULT)?, output,
            ),
            args,
            &mut Destination {
                ram,
                root,
                frames: &mut self.frames,
                remaining_pages: if request.address_limit == RLIM_INFINITY {
                    u32::MAX
                } else {
                    request.address_limit / PAGE
                },
            },
        );
        let (pc, arguments) = match result {
            Ok(image) => image,
            Err(error) => {
                unsafe { self.release_process_in(base, root) };
                return Err(error);
            }
        };
        Ok(ExecImage {
            root,
            pc,
            sp: exec::STACK_TOP,
            start_block: exec::STACK_TOP,
            arguments,
            command: if args[..2] == [0, 0] {
                [0; dcpu32_os_abi::process::NAME_BYTES]
            } else {
                dcpu32_os_abi::process::command_name(&args[dcpu32_os_abi::EXEC_ARG_HEADER_BYTES..])
            },
        })
    }

    // base is zero on hardware; tests supply an aligned backing allocation.
    // Safety: source frames and the pool must be accessible RAM
    // at base + physical address and be exclusively managed by the supervisor.
    unsafe fn clone_in(&mut self, base: usize, parent: u32) -> Result<u32, u32> {
        let word = |address: u32| (base + address as usize) as *mut u32;
        let source_frame = |pa: u32| {
            if pa == 0 || pa % PAGE != 0 || pa >= self.limit
                || (self.frames.contains(pa) && !self.frames.allocated(pa))
            {
                return Err(EFAULT);
            }
            Ok(())
        };
        source_frame(parent)?;
        // Check the complete source before writing. In particular, a bad
        // late page must never allow us to overwrite a live source frame.
        let mut frames = 1;
        for dir in 0..ENTRIES {
            let pde = unsafe { word(parent + dir * 4).read() };
            if pde == 0 {
                continue;
            }
            if pde & !FRAME != 1 {
                return Err(EFAULT);
            }
            let table = pde & FRAME;
            source_frame(table)?;
            frames += 1 + u32::from(self.frames.grant_table(table).is_some());
            for i in 0..ENTRIES {
                let pte = unsafe { word(table + i * 4).read() };
                if pte == 0 || file_end(pte) {
                    continue;
                }
                // Valid user flags with W => R and W mutually exclusive with X.
                if !matches!(pte & !FRAME, 0x11 | 0x13 | 0x17 | 0x19 | 0x1b) {
                    return Err(EFAULT);
                }
                let frame = pte & FRAME;
                source_frame(frame)?;
                frames += u32::from(self.frames.shared_refs(frame) == 0);
            }
        }
        if frames > self.frames.available() {
            return Err(ENOMEM);
        }

        let root = self.frames.take().expect("validated clone capacity");
        unsafe { ptr::write_bytes(word(root), 0, ENTRIES as usize) };
        for dir in 0..ENTRIES {
            let pde = unsafe { word(parent + dir * 4).read() };
            if pde == 0 {
                continue;
            }
            let src_table = pde & FRAME;
            let table = self.frames.take().expect("validated clone capacity");
            let grants = self.frames.grant_table(src_table);
            if let Some(grants) = grants {
                let child_grants = self.frames.allocate_grant_table(table);
                unsafe { ptr::copy_nonoverlapping(word(grants), word(child_grants), ENTRIES as usize) };
            }
            unsafe {
                ptr::write_bytes(word(table), 0, ENTRIES as usize);
                word(root + dir * 4).write(table | 1);
            }
            for i in 0..ENTRIES {
                let pte = unsafe { word(src_table + i * 4).read() };
                if file_end(pte) {
                    if pte & EOF_EXTENT != 0 { self.frames.retain_shared(pte & FRAME); }
                    else { self.frames.retain_lease(pte / PAGE); }
                    unsafe { word(table + i * 4).write(pte) };
                } else if pte != 0 {
                    let source = pte & FRAME;
                    let frame = if self.frames.shared_refs(source) != 0 {
                        self.frames.retain_shared(source);
                        let grant = Ram { base, limit: self.limit }.grant(grants, i);
                        self.frames.retain_lease(grant.lease());
                        source
                    } else {
                        let frame = self.frames.take().expect("validated clone capacity");
                        unsafe { ptr::copy_nonoverlapping(word(source), word(frame), ENTRIES as usize) };
                        let lease = self.frames.frame_lease(source);
                        if lease != 0 {
                            self.frames.attach_lease(frame, lease);
                        }
                        frame
                    };
                    unsafe { word(table + i * 4).write(frame | (pte & !FRAME)) };
                }
            }
        }
        Ok(root)
    }
}

fn publish_code(_root: u32) {
    #[cfg(not(test))]
    unsafe {
        unsafe extern "C" {
            fn invalidate_child_asid(root: u32);
        }
        invalidate_child_asid(_root);
    }
}

// Constructed only by unsafe entry points that supply the physical RAM backing.
struct Ram {
    base: usize,
    limit: u32,
}

const _: () = assert!(Ram::GRANT_COUNT + size_of::<u32>() as u32 <= PAGE);

impl Ram {
    // Per PTE, store one low tag byte, a u16 backing-page index, and a
    // nibble containing the upper tag bits and the keep-available flag.
    const GRANT_UPPER_TAGS: u32 = 3 * ENTRIES;
    const GRANT_COUNT: u32 = Self::GRANT_UPPER_TAGS + ENTRIES / 2;
    const UPPER_TAG: u8 = (((1 << PageGrant::FILE_PAGE_SHIFT) - 1) >> 8) as u8;
    const KEEP_AVAILABLE: u8 = 8;

    fn grant_upper_tag(&self, table: u32, index: u32) -> (*mut u8, u32) {
        let tags = self.word(table + Self::GRANT_UPPER_TAGS).cast::<u8>();
        (unsafe { tags.add(index as usize / 2) }, index % 2 * 4)
    }

    fn grant(&self, table: Option<u32>, index: u32) -> PageGrant {
        table.map_or(PageGrant::default(), |table| {
            let low = unsafe { self.word(table).cast::<u8>().add(index as usize).read() };
            let (upper, shift) = self.grant_upper_tag(table, index);
            let upper = unsafe { upper.read() } >> shift;
            let tag = u32::from(low) | u32::from(upper & Self::UPPER_TAG) << 8;
            if tag == 0 {
                return PageGrant::default();
            }
            let page = unsafe { self.word(table + ENTRIES).cast::<u16>().add(index as usize).read() };
            let grant = PageGrant(u32::from(page) << PageGrant::FILE_PAGE_SHIFT | tag);
            if upper & Self::KEEP_AVAILABLE != 0 { grant.keep_available() } else { grant }
        })
    }

    fn replace_grant(&self, table: u32, index: u32, grant: PageGrant) -> PageGrant {
        let previous = self.grant(Some(table), index);
        unsafe {
            self.word(table).cast::<u8>().add(index as usize).write(grant.0 as u8);
            self.word(table + ENTRIES).cast::<u16>().add(index as usize)
                .write((grant.0 >> PageGrant::FILE_PAGE_SHIFT) as u16);
            let (upper, shift) = self.grant_upper_tag(table, index);
            let flags = ((grant.0 >> 8) as u8 & Self::UPPER_TAG)
                | if grant.reserves_page() { 0 } else { Self::KEEP_AVAILABLE };
            upper.write((upper.read() & !(0xf << shift)) | (flags << shift));
            if (previous.0 == 0) != (grant.0 == 0) {
                let count = self.word(table + Self::GRANT_COUNT);
                let occupied = count.read() + u32::from(grant.0 != 0) - u32::from(previous.0 != 0);
                count.write(occupied);
            }
        }
        previous
    }

    fn grant_table_empty(&self, table: u32) -> bool {
        unsafe { self.word(table + Self::GRANT_COUNT).read() == 0 }
    }
}

/// A checked IPC buffer spans at most two pages.
struct Window {
    start: u32,
    first_len: u32,
    tail: u32,
    mapped_writes: [PageGrant; 2],
}

impl Window {
    fn at(&self, offset: u32, len: u32) -> (u32, u32) {
        if offset < self.first_len {
            (self.start + offset, self.first_len - offset)
        } else {
            (self.tail + offset - self.first_len, len - offset)
        }
    }
}

struct CopyPlan {
    source: Window,
    destination: Window,
    len: u32,
}

impl CopyPlan {
    unsafe fn copy(&self, ram: &Ram) {
        let mut done = 0;
        while done < self.len {
            let (from, available) = self.source.at(done, self.len);
            let (to, space) = self.destination.at(done, self.len);
            let count = available.min(space);
            unsafe {
                ptr::copy_nonoverlapping(
                    ram.word(from).cast::<u8>(), ram.word(to).cast::<u8>(), count as usize,
                )
            };
            done += count;
        }
    }
}

impl Ram {
    fn copy_plan(&self, request: BufferCopy, frames: &FramePool) -> Result<CopyPlan, u32> {
        let source = self.window(request.source_root, request.source, request.len, None)?;
        let destination = self.window(request.destination_root, request.destination, request.len, Some(frames))?;
        // Distinct address spaces can map the same shared frames.
        let source_frames = [source.start & FRAME, source.tail];
        let destination_frames = [destination.start & FRAME, destination.tail];
        if source_frames.iter().any(|f| *f != 0 && destination_frames.contains(f)) {
            return Err(EFAULT);
        }
        Ok(CopyPlan { source, destination, len: request.len })
    }

    fn word(&self, address: u32) -> *mut u32 {
        (self.base + address as usize) as *mut u32
    }

    fn frame(&self, address: u32) -> Result<u32, u32> {
        if address == 0 || address >= self.limit || address & !FRAME != 0 {
            return Err(EFAULT);
        }
        Ok(address)
    }

    fn next_user_map(&self, root: u32, mut page: u32, frames: &FramePool) -> Result<[u32; 6], u32> {
        let root = self.frame(root)?;
        let mut run = [0; 6];
        while page < ENTRIES * ENTRIES {
            let directory = page / ENTRIES;
            let pde = unsafe { self.word(root + directory * 4).read() };
            if pde == 0 {
                if run[1] != 0 { break; }
                page = (directory + 1) * ENTRIES;
                continue;
            }
            if pde & !FRAME != 1 { return Err(EFAULT); }
            let table = self.frame(pde & FRAME)?;
            let tags = frames.grant_table(table);
            while page / ENTRIES == directory {
                let index = page % ENTRIES;
                let pte = unsafe { self.word(table + 4 * index).read() };
                if pte & 0x11 != 0x11 && !file_end(pte) {
                    if run[1] != 0 { return Ok(run); }
                } else {
                    let grant = self.grant(tags, index);
                    let present = !file_end(pte);
                    let frame = pte & FRAME;
                    let lease = if !present { frames.end_lease(pte) } else if grant.lease() != 0 {
                        grant.lease()
                    } else { frames.frame_lease(frame) };
                    let shared = grant.is_anonymous_alias() || (present && frames.shared_refs(frame) != 0)
                        || (lease != 0 && (frames.read_only_lease(lease) || frames.borrowed_lease(lease)));
                    let mut flags = (pte >> 1) & 7;
                    if grant.wants_write() { flags |= vm::PROT_WRITE; }
                    if shared { flags |= 8; }
                    let offset = if !shared && lease != 0 {
                        // Each private publication owns its lease. The POSIX
                        // service knows its original virtual base and file offset.
                        u64::from(page) * u64::from(PAGE)
                    } else if !present && pte & EOF_EXTENT != 0 {
                        let extent = self.frame(frame)?;
                        let base = unsafe { self.word(extent).read() };
                        let low = unsafe { self.word(extent + 4).read() };
                        let high = unsafe { self.word(extent + 8).read() };
                        (u64::from(low) | u64::from(high) << 32) + u64::from(page * PAGE - base)
                    } else if grant.lease() != 0 {
                        u64::from(grant.file_offset())
                    } else if present && lease != 0 {
                        frames.cached_offset(frame).unwrap_or(0)
                    } else { 0 };
                    let first_offset = u64::from(run[3]) | (u64::from(run[5]) << 32);
                    if run[1] == 0 {
                        run = [page, page + 1, flags, offset as u32, lease, (offset >> 32) as u32];
                    } else if flags != run[2] || run[4] != lease ||
                        (lease != 0 && offset != first_offset + u64::from(page - run[0]) * u64::from(PAGE)) {
                        return Ok(run);
                    } else { run[1] = page + 1; }
                }
                page += 1;
            }
        }
        Ok(run)
    }

    fn user_pages(&self, root: u32) -> Result<u32, u32> {
        Ok(self.user_page_counts(root)?[0])
    }

    fn user_page_counts(&self, root: u32) -> Result<[u32; 2], u32> {
        let root = self.frame(root)?;
        let mut pages = [0; 2];
        for index in 0..ENTRIES {
            let entry = unsafe { self.word(root + index * 4).read() };
            if entry == 0 {
                continue;
            }
            if entry & !FRAME != 1 {
                return Err(EFAULT);
            }
            let table = self.frame(entry & FRAME)?;
            for index in 0..ENTRIES {
                let pte = unsafe { self.word(table + index * 4).read() };
                // Present user mappings consume address space even with PROT_NONE.
                let resident = pte & 0x11 == 0x11;
                pages[0] += u32::from(resident || file_end(pte));
                pages[1] += u32::from(resident);
            }
        }
        Ok(pages)
    }

    fn user_entry(&self, root: u32, va: u32) -> Result<(u32, u32), u32> {
        let pde = unsafe { self.word(root + (va >> 22) * 4).read() };
        if pde & !FRAME != 1 {
            return Err(EFAULT);
        }
        let table = self.frame(pde & FRAME)?;
        Ok((table, (va / PAGE) % ENTRIES))
    }

    fn user_pte(&self, root: u32, va: u32) -> Result<u32, u32> {
        let (table, index) = self.user_entry(root, va)?;
        Ok(unsafe { self.word(table + index * 4).read() })
    }

    fn user_page(&self, root: u32, va: u32) -> UserPage {
        let pte = self.frame(root).and_then(|root| self.user_pte(root, va)).unwrap_or(0);
        if file_end(pte) {
            UserPage::FileEnd((pte & 0x0e) >> 1)
        } else if resident_pte(pte) {
            UserPage::Present
        } else {
            UserPage::Unmapped
        }
    }

    /// Translate only ordinary user RAM. Device PTEs may grant user access
    /// but never yield a frame in the physical RAM window.
    fn user_frame(&self, root: u32, va: u32, write: Option<&FramePool>) -> Result<(u32, PageGrant), u32> {
        let (table, index) = self.user_entry(root, va)?;
        let pte = unsafe { self.word(table + index * 4).read() };
        let flags = pte & !FRAME;
        if !matches!(flags, 0x13 | 0x17 | 0x1b) {
            return Err(EFAULT);
        }
        let mut writes = PageGrant::default();
        if let Some(frames) = write {
            let grant = self.grant(frames.grant_table(table), index);
            if flags != 0x17 && !grant.wants_write() {
                return Err(EFAULT);
            }
            writes = grant;
        }
        Ok((self.frame(pte & FRAME)?, writes))
    }

    fn resolve_word(&self, root: u32, address: u32, expected: Option<u32>, frames: &FramePool) -> Result<u32, u32> {
        self.checked_word(root, address, expected, Some(frames))
    }

    fn checked_word(&self, root: u32, address: u32, expected: Option<u32>, write: Option<&FramePool>) -> Result<u32, u32> {
        if address % 4 != 0 {
            return Err(EINVAL);
        }
        let (frame, _) = self.user_frame(self.frame(root)?, address, write)?;
        let physical = frame | (address & !FRAME);
        if let Some(expected) = expected {
            if unsafe { self.word(physical).read() } != expected {
                return Err(EAGAIN);
            }
        }
        Ok(physical)
    }

    fn check_word_alias(&self, root: u32, address_hint: u32, physical: u32, frames: &FramePool) -> Result<(), u32> {
        if self.resolve_word(root, address_hint, None, frames) == Ok(physical) {
            return Ok(());
        }
        let root = self.frame(root)?;
        let frame = self.frame(physical & FRAME)?;
        for directory in 0..ENTRIES {
            let pde = unsafe { self.word(root + directory * 4).read() };
            if pde & !FRAME != 1 {
                continue;
            }
            let table = self.frame(pde & FRAME)?;
            for index in 0..ENTRIES {
                let pte = unsafe { self.word(table + index * 4).read() };
                if pte & FRAME == frame {
                    let address = (directory << 22) | (index * PAGE) | (physical & !FRAME);
                    if self.resolve_word(root, address, None, frames) == Ok(physical) {
                        return Ok(());
                    }
                }
            }
        }
        Err(EFAULT)
    }

    fn window(&self, root: u32, va: u32, len: u32, write: Option<&FramePool>) -> Result<Window, u32> {
        let offset = va & !FRAME;
        if len == 0 || len as usize > ARCHIVE_FRAME_MAX || offset + len > 2 * PAGE {
            return Err(EFAULT);
        }
        let last = va.checked_add(len - 1).ok_or(EFAULT)?;
        let root = self.frame(root)?;
        let first_len = len.min(PAGE - offset);
        let (first, first_writes) = self.user_frame(root, va, write)?;
        let (tail, last_writes) = if first_len < len {
            self.user_frame(root, last, write)?
        } else {
            (0, PageGrant::default())
        };
        Ok(Window {
            start: first + offset,
            first_len,
            tail,
            mapped_writes: [first_writes, last_writes],
        })
    }

    fn validate_span(&self, root: u32, va: u32, len: u32, write: Option<&FramePool>) -> Result<(), u32> {
        let root = self.frame(root)?;
        if len == 0 {
            return Ok(());
        }
        let last = va.checked_add(len - 1).ok_or(EFAULT)? & FRAME;
        let mut page = va & FRAME;
        loop {
            self.user_frame(root, page, write)?;
            if page == last {
                return Ok(());
            }
            page += PAGE;
        }
    }

    fn validate_exec_staging(&self, root: u32, va: u32, len: u32, frames: &FramePool) -> Result<(), u32> {
        let end = va.checked_add(len).filter(|&end| end <= vm::END).ok_or(EFAULT)?;
        for page in ((va & FRAME)..end).step_by(PAGE as usize) {
            let (table, index) = self.user_entry(root, page)?;
            let pte = unsafe { self.word(table + index * 4).read() };
            let frame = pte & FRAME;
            if pte & !FRAME != 0x17
                || !frames.allocated(frame)
                || frames.shared_refs(frame) != 0
                || frames.dma_page(frame)
                || self.grant(frames.grant_table(table), index) != PageGrant::default()
            {
                return Err(EFAULT);
            }
        }
        Ok(())
    }

    fn copy_user(&self, root: u32, mut va: u32, mut output: &mut [u8]) -> Result<(), u32> {
        let root = self.frame(root)?;
        if !output.is_empty() {
            va.checked_add(output.len() as u32 - 1).ok_or(EFAULT)?;
        }
        while !output.is_empty() {
            let (frame, _) = self.user_frame(root, va, None)?;
            let offset = va & !FRAME;
            let n = output.len().min((PAGE - offset) as usize);
            unsafe {
                ptr::copy_nonoverlapping(
                    self.word(frame + offset).cast::<u8>(),
                    output.as_mut_ptr(),
                    n,
                )
            };
            va = va.wrapping_add(n as u32);
            output = &mut output[n..];
        }
        Ok(())
    }

    fn write_user(&self, root: u32, address: u32, bytes: &[u8], frames: &FramePool) -> Result<[PageGrant; 2], u32> {
        let len = u32::try_from(bytes.len()).map_err(|_| EFAULT)?;
        let window = self.window(root, address, len, Some(frames))?;
        let mut done = 0;
        while done < len {
            let (destination, count) = window.at(done, len);
            unsafe {
                ptr::copy_nonoverlapping(
                    bytes.as_ptr().add(done as usize),
                    self.word(destination).cast::<u8>(),
                    count as usize,
                )
            };
            done += count;
        }
        Ok(window.mapped_writes)
    }
}

struct Destination<'a> {
    ram: Ram,
    root: u32,
    frames: &'a mut FramePool,
    remaining_pages: u32,
}

impl Destination<'_> {
    fn zero_page(&mut self) -> Result<u32, u32> {
        let frame = self.frames.take()?;
        unsafe { ptr::write_bytes(self.ram.word(frame), 0, ENTRIES as usize) };
        Ok(frame)
    }

    fn map(&mut self, va: u32, flags: u32) -> Result<u32, u32> {
        let dir = self.ram.word(self.root + (va >> 22) * 4);
        let mut table = unsafe { dir.read() } & FRAME;
        if table == 0 {
            table = self.zero_page()?;
            unsafe { dir.write(table | 1) };
        }
        let slot = self.ram.word(table + ((va >> 12) & 1023) * 4);
        let entry = unsafe { slot.read() };
        if entry != 0 {
            if entry & !FRAME != flags {
                return Err(EINVAL);
            }
            return Ok(entry & FRAME);
        }
        self.remaining_pages = self.remaining_pages.checked_sub(1).ok_or(ENOMEM)?;
        let pa = self.zero_page()?;
        unsafe { slot.write(pa | flags) };
        Ok(pa)
    }
}

impl exec::AddressSpace for Destination<'_> {
    fn region(
        &mut self,
        mut va: u32,
        mut size: u32,
        initialized: u32,
        flags: u32,
        mut read: impl FnMut(u32, &mut [u8]) -> Result<(), u32>,
    ) -> Result<(), u32> {
        let mut copied = 0;
        while size > 0 {
            let offset = va & !FRAME;
            let pa = self.map(va, flags)? + offset;
            let chunk = size.min(PAGE - offset);
            let n = (initialized - copied).min(chunk);
            if n != 0 {
                // The frame is private to the destination. File reads
                // use validated boot frames and launch data is on the kernel stack.
                let bytes = unsafe { slice::from_raw_parts_mut(self.ram.word(pa).cast::<u8>(), n as usize) };
                read(copied, bytes)?;
                copied += n;
            }
            va += chunk;
            size -= chunk;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_grant_keeps_lease_offset_and_flags_disjoint() {
        let last_file_page = u16::MAX as u32;
        for lease in [1, 64, 65, 256, 257, 512] {
            for file_page in [0, 1, last_file_page] {
                let read_only = PageGrant::new(lease, false, file_page);
                assert!(read_only.read_only());
                assert_eq!(read_only.with_write(true), read_only);

                let writable = PageGrant::new(lease, true, file_page);
                assert!(!writable.wants_write());
                let written = writable.with_write(true).keep_available();
                assert!(written.wants_write());
                assert!(!written.reserves_page());
                for grant in [read_only, writable, written] {
                    assert_eq!(grant.lease(), lease);
                    assert_eq!(grant.file_offset(), file_page * PAGE);
                    assert!(!grant.is_anonymous_alias());
                }
            }
        }
        for writable in [false, true] {
            let alias = PageGrant::anonymous_alias(writable);
            assert!(alias.is_anonymous_alias());
            assert_eq!(alias.lease(), 0);
            assert_eq!(alias.read_only(), !writable);
        }
    }

    #[test]
    fn grant_table_preserves_adjacent_tags_and_high_lease_ids() {
        let mut words = vec![0u32; 2 * ENTRIES as usize];
        let ram = Ram { base: words.as_mut_ptr() as usize, limit: 2 * PAGE };
        let table = PAGE;
        let last = ENTRIES - 1;
        let left = PageGrant::new(257, false, 1);
        let right = PageGrant::new(512, true, u16::MAX as u32).with_write(true).keep_available();

        assert!(ram.grant_table_empty(table));
        assert_eq!(ram.replace_grant(table, last - 1, left), PageGrant::default());
        assert_eq!(ram.replace_grant(table, last, right), PageGrant::default());
        assert_eq!(ram.grant(Some(table), last - 1), left);
        assert_eq!(ram.grant(Some(table), last), right);

        assert_eq!(ram.replace_grant(table, last - 1, PageGrant::default()), left);
        assert!(!ram.grant_table_empty(table));
        assert_eq!(ram.grant(Some(table), last), right);
        assert_eq!(ram.replace_grant(table, last, PageGrant::default()), right);
        assert!(ram.grant_table_empty(table));
    }

    #[test]
    fn volatile_lease_release_waits_for_the_last_reference() {
        let mut frames = FramePool::new();
        let lease = vm::MAPPING_SLOTS as u32;
        let bank = vm::MAPPING_BANKS - 1;
        frames.mark_borrowed_lease(lease);
        frames.retain_lease(lease);
        frames.retain_lease(lease);
        assert!(frames.borrowed_lease(lease));
        assert!(!frames.read_only_lease(lease));
        frames.note_mapped_writes([PageGrant::new(lease, true, 0).with_write(true)]);
        assert!(!frames.take_mapped_write_notice());
        frames.release_lease(lease);
        assert_eq!(frames.take_released_leases(bank), 0);
        frames.release_lease(lease);
        assert!(!frames.unused_lease(lease));
        assert_eq!(frames.take_released_leases(0), 0);
        assert_eq!(frames.take_released_leases(bank), 1 << 63);
        assert!(frames.unused_lease(lease));
    }

    #[test]
    fn word_alias_must_be_writable_user_ram() {
        let mut words = vec![0u32; 8 * ENTRIES as usize];
        let ram = Ram { base: words.as_mut_ptr() as usize, limit: 8 * PAGE };
        let mut memory = ForkMemory::new();
        memory.configure(PAGE, ram.limit);
        let root = PAGE;
        let table = 2 * PAGE;
        let frame = 3 * PAGE;
        let physical = frame + 8;
        let hint = 8;
        let alias = (table / 4 + 2) as usize;
        words[(root / 4) as usize] = table | 1;
        words[alias] = frame | 0x13;
        assert_eq!(ram.check_word_alias(root, hint, physical, &memory.frames), Err(EFAULT));
        words[alias] = frame | 0x17;
        assert_eq!(ram.check_word_alias(root, hint, physical, &memory.frames), Ok(()));
        assert_eq!(ram.check_word_alias(root, 2 * PAGE + 8, physical, &memory.frames), Ok(()));
        assert_eq!(ram.check_word_alias(root, hint, 4 * PAGE + 8, &memory.frames), Err(EFAULT));
    }

    #[test]
    fn copy_checks_both_page_windows_before_writing_the_first_byte() {
        let mut words = vec![0u32; 16 * ENTRIES as usize];
        let base = words.as_mut_ptr() as usize;
        let mut memory = ForkMemory::new();
        memory.configure(PAGE, 16 * PAGE);
        // Rights and physical frame order differ across the two address spaces.
        words[(PAGE / 4) as usize] = 2 * PAGE | 1;
        words[(2 * PAGE / 4 + 1) as usize] = 3 * PAGE | 0x13;
        words[(2 * PAGE / 4 + 2) as usize] = 7 * PAGE | 0x1b;
        words[(4 * PAGE / 4) as usize] = 5 * PAGE | 1;
        words[(5 * PAGE / 4 + 2) as usize] = 9 * PAGE | 0x17;
        let last_pte = (5 * PAGE / 4 + 3) as usize;
        let source = 4 * PAGE - 5;
        let destination = 10 * PAGE - 3;
        let data = b"0123456789";
        let physical = |pa: u32| (base + pa as usize) as *mut u8;
        unsafe {
            ptr::copy_nonoverlapping(data.as_ptr(), physical(source), 5);
            ptr::copy_nonoverlapping(data[5..].as_ptr(), physical(7 * PAGE), 5);
            ptr::write_bytes(physical(destination - 1), 0xff, 4);
            ptr::write_bytes(physical(12 * PAGE), 0xff, 8);
        }
        let request = BufferCopy {
            source_root: PAGE,
            source: 2 * PAGE - 5,
            destination_root: 4 * PAGE,
            destination: 3 * PAGE - 3,
            len: data.len() as u32,
        };
        for denied in [0, 12 * PAGE | 0x1b, 0xffff_3000 | 0x17, 7 * PAGE | 0x17] {
            words[last_pte] = denied;
            assert_eq!(unsafe { memory.copy_to_caller_in(base, request) }, Err(EFAULT));
            assert_eq!(unsafe { core::slice::from_raw_parts(physical(destination - 1), 4) }, &[0xff; 4]);
            assert_eq!(unsafe { core::slice::from_raw_parts(physical(12 * PAGE), 8) }, &[0xff; 8]);
        }
        words[last_pte] = 12 * PAGE | 0x17;
        let last_source = (2 * PAGE / 4 + 2) as usize;
        words[last_source] = 7 * PAGE | 0x19; // execute-only
        assert_eq!(unsafe { memory.copy_to_caller_in(base, request) }, Err(EFAULT));
        assert_eq!(unsafe { core::slice::from_raw_parts(physical(destination - 1), 4) }, &[0xff; 4]);
        words[last_source] = 7 * PAGE | 0x1b;
        assert_eq!(unsafe { memory.copy_to_caller_in(base, request) }, Ok(()));
        assert_eq!(unsafe { core::slice::from_raw_parts(physical(destination), 3) }, b"012");
        assert_eq!(unsafe { core::slice::from_raw_parts(physical(12 * PAGE), 7) }, b"3456789");
        assert_eq!(unsafe { *physical(destination - 1) }, 0xff);
        assert_eq!(unsafe { *physical(12 * PAGE + 7) }, 0xff);

        let ram = Ram { base, limit: 16 * PAGE };
        words[last_pte] = 12 * PAGE | 0x13;
        assert_eq!(ram.write_user(4 * PAGE, 3 * PAGE - 3, b"abcdefghij", &memory.frames), Err(EFAULT));
        assert_eq!(unsafe { core::slice::from_raw_parts(physical(destination), 3) }, b"012");
        words[last_pte] = 12 * PAGE | 0x17;
        assert_eq!(ram.write_user(4 * PAGE, 3 * PAGE - 3, b"abcdefghij", &memory.frames),
            Ok([PageGrant::default(); 2]));
        assert_eq!(unsafe { core::slice::from_raw_parts(physical(destination), 3) }, b"abc");
        assert_eq!(unsafe { core::slice::from_raw_parts(physical(12 * PAGE), 7) }, b"defghij");
    }

    #[test]
    fn archive_frame_copy_checks_the_tail_and_rejects_three_page_windows() {
        let mut words = vec![0u32; 16 * ENTRIES as usize];
        let base = words.as_mut_ptr() as usize;
        let at = |address: u32| address as usize / 4;
        let mut memory = ForkMemory::new();
        memory.configure(PAGE, 16 * PAGE);
        words[at(PAGE)] = 2 * PAGE | 1;
        words[at(2 * PAGE) + 1] = 3 * PAGE | 0x13;
        words[at(2 * PAGE) + 2] = 7 * PAGE | 0x13;
        words[at(4 * PAGE)] = 5 * PAGE | 1;
        words[at(5 * PAGE) + 1] = 9 * PAGE | 0x17;
        let destination_tail = at(5 * PAGE) + 2;
        words[destination_tail] = 12 * PAGE | 0x13;
        let physical = |address: u32| (base + address as usize) as *mut u8;
        unsafe {
            ptr::write_bytes(physical(3 * PAGE), 0x11, PAGE as usize);
            ptr::write_bytes(physical(7 * PAGE), 0x22, PAGE as usize);
        }
        let request = BufferCopy {
            source_root: PAGE, source: PAGE + 1, destination_root: 4 * PAGE,
            destination: PAGE + 1, len: ARCHIVE_FRAME_MAX as u32,
        };
        assert_eq!(unsafe { memory.copy_to_caller_in(base, request) }, Err(EFAULT));
        words[destination_tail] = 12 * PAGE | 0x17;
        let three_pages = BufferCopy { destination: 2 * PAGE - 1, ..request };
        assert_eq!(unsafe { memory.copy_to_caller_in(base, three_pages) }, Err(EFAULT));
        assert_eq!(unsafe { *physical(9 * PAGE + 1) }, 0);
        assert_eq!(unsafe { *physical(10 * PAGE - 1) }, 0);
        assert_eq!(unsafe { *physical(12 * PAGE) }, 0);
        assert_eq!(unsafe { memory.copy_to_caller_in(base, request) }, Ok(()));
        let head = unsafe { slice::from_raw_parts(physical(9 * PAGE + 1), PAGE as usize - 1) };
        let tail = unsafe { slice::from_raw_parts(physical(12 * PAGE), ARCHIVE_FRAME_MAX + 1 - PAGE as usize) };
        assert!(head.iter().all(|&byte| byte == 0x11));
        assert!(tail.iter().all(|&byte| byte == 0x22));
        assert_eq!(unsafe { *physical(9 * PAGE) }, 0);
        assert_eq!(unsafe { *physical(12 * PAGE + tail.len() as u32) }, 0);
    }

    #[test]
    fn a_long_user_write_validates_the_last_page_before_copying() {
        let mut words = vec![0u32; 10 * ENTRIES as usize];
        let base = words.as_mut_ptr() as usize;
        let mut memory = ForkMemory::new();
        memory.configure(PAGE, 10 * PAGE);
        let root = PAGE;
        let table = 2 * PAGE;
        let entry = |index: usize| (table / 4) as usize + index;
        words[(root / 4) as usize] = table | 1;
        words[entry(1)] = 3 * PAGE | 0x17;
        words[entry(2)] = 6 * PAGE | 0x17;
        words[entry(3)] = 8 * PAGE | 0x13;

        let address = 2 * PAGE - 1;
        let output = [0x5a; ARCHIVE_FRAME_MAX + 1];
        assert_eq!(memory.write_user_in(base, root, address, &output), Err(EFAULT));
        assert!(words[(3 * ENTRIES) as usize..].iter().all(|&word| word == 0));

        words[entry(3)] = 8 * PAGE | 0x17;
        assert_eq!(memory.write_user_in(base, root, address, &output), Ok(()));
        let ram = Ram { base, limit: 10 * PAGE };
        let mut readback = [0; ARCHIVE_FRAME_MAX + 3];
        assert_eq!(ram.copy_user(root, address - 1, &mut readback), Ok(()));
        assert_eq!(readback[0], 0);
        assert_eq!(&readback[1..readback.len() - 1], &output);
        assert_eq!(readback[readback.len() - 1], 0);
    }

    #[test]
    fn a_fault_in_the_last_prefixed_vector_span_leaves_every_destination_unchanged() {
        use crate::scheduler::VectorSpan;

        let mut words = vec![0u32; 10 * ENTRIES as usize];
        let base = words.as_mut_ptr() as usize;
        let at = |address: u32| address as usize / 4;
        let mut memory = ForkMemory::new();
        memory.configure(PAGE, 10 * PAGE);
        words[at(PAGE)] = 2 * PAGE | 1;
        words[at(2 * PAGE) + 1] = 3 * PAGE | 0x17;
        words[at(4 * PAGE)] = 5 * PAGE | 1;
        words[at(5 * PAGE) + 1] = 6 * PAGE | 0x13;
        let physical = |address: u32| (base + address as usize) as *mut u8;
        let mut spans = [VectorSpan { address: PAGE, length: 1 }; IO_GRANT_SPANS_MAX];
        for (index, span) in spans.iter_mut().enumerate() {
            span.address += index as u32;
            unsafe { *physical(6 * PAGE + index as u32) = index as u8 + 1 };
        }
        spans.last_mut().unwrap().address = 2 * PAGE;
        let request = || VectorCopy {
            spans: &spans, offset: 0, count: IO_GRANT_SPANS_MAX as u32,
            client_root: PAGE, service_root: 4 * PAGE, service_address: PAGE, to_client: true,
        };
        assert_eq!(unsafe { memory.copy_vector_in(base, request()) }, Err(EFAULT));
        assert_eq!(unsafe { core::slice::from_raw_parts(physical(3 * PAGE), IO_GRANT_SPANS_MAX - 1) },
            &[0; IO_GRANT_SPANS_MAX - 1]);

        words[at(2 * PAGE) + 2] = 7 * PAGE | 0x17;
        assert_eq!(unsafe { memory.copy_vector_in(base, request()) }, Ok(()));
        for index in 0..IO_GRANT_SPANS_MAX - 1 {
            assert_eq!(unsafe { *physical(3 * PAGE + index as u32) }, index as u8 + 1);
        }
        assert_eq!(unsafe { *physical(7 * PAGE) }, IO_GRANT_SPANS_MAX as u8);
    }

    #[test]
    fn private_copy_preserves_rights_and_slot_reuse_removes_old_mappings() {
        let mut words = std::vec![0u32; 128 * ENTRIES as usize];
        let base = words.as_mut_ptr() as usize;
        let at = |address: u32| address as usize / 4;
        let mut memory = ForkMemory::new();
        memory.configure(8 * PAGE, 128 * PAGE);
        words[at(PAGE)] = 2 * PAGE + 1;
        words[at(2 * PAGE)] = 3 * PAGE + 0x17;
        words[at(2 * PAGE) + 1] = 4 * PAGE + 0x1b;
        words[at(3 * PAGE)] = 17;
        let child = unsafe { memory.clone_in(base, PAGE) }.unwrap();
        let table = words[at(child)] & FRAME;
        let page = words[at(table)];
        assert_eq!(page & !FRAME, 0x17);
        assert_eq!(words[at(table) + 1] & !FRAME, 0x1b);
        assert_eq!(words[at(page & FRAME)], 17);
        words[at(page & FRAME)] = 23;
        assert_eq!(words[at(3 * PAGE)], 17);

        words[at(2 * PAGE) + 1] = 0;
        unsafe { memory.release_process_in(base, child) };
        assert_eq!(unsafe { memory.clone_in(base, PAGE) }, Ok(child));
        assert_eq!(words[at(table) + 1], 0);
        assert_eq!(words[at(page & FRAME)], 17);
    }

    #[test]
    fn malformed_mappings_and_exhaustion_leave_the_destination_untouched() {
        let mut words = std::vec![0u32; 128 * ENTRIES as usize];
        let base = words.as_mut_ptr() as usize;
        let mut memory = ForkMemory::new();
        memory.configure(8 * PAGE, 9 * PAGE);
        let free_frame = 8 * PAGE;
        words[(free_frame / 4) as usize] = 99;
        words[(PAGE / 4) as usize] = 2 * PAGE | 1;
        for bad in [0xffff2000 | 0x17, 3 * PAGE | 0x1f, free_frame | 0x13] {
            words[(2 * PAGE / 4) as usize] = bad;
            assert_eq!(
                unsafe { memory.clone_in(base, PAGE) },
                Err(EFAULT)
            );
        }
        words[(2 * PAGE / 4) as usize] = 3 * PAGE | 0x17;
        assert_eq!(
            unsafe { memory.clone_in(base, PAGE) },
            Err(ENOMEM)
        );
        assert_eq!(words[(free_frame / 4) as usize], 99);
    }

    // Two loadable segments, one executable instruction and a writable BSS tail.
    fn program() -> Vec<u8> {
        let mut file = vec![0u8; 0x202];
        file[..9].copy_from_slice(b"\x7fELF\x01\x01\x01\x00\x00");
        file[16] = 2;
        file[20] = 1;
        file[24..28].copy_from_slice(&0x4100u32.to_le_bytes());
        file[28] = 52;
        file[36..40].copy_from_slice(&0x4443_0101u32.to_le_bytes());
        file[40] = 52;
        file[42] = 32;
        file[44] = 2;
        for (index, ph) in [
            [1u32, 0x100, 0x4100, 0, 4, 4, 5, PAGE],
            [1u32, 0x200, 0x6200, 0, 2, 8, 6, PAGE],
        ]
        .into_iter()
        .enumerate()
        {
            for (i, field) in ph.into_iter().enumerate() {
                let offset = 52 + 32 * index + i * 4;
                file[offset..offset + 4].copy_from_slice(&field.to_le_bytes());
            }
        }
        file[0x100..0x104].copy_from_slice(b"code");
        file[0x200..].copy_from_slice(b"rw");
        file
    }

    #[test]
    fn exec_rejects_invalid_profile_entry_ranges_permissions_and_reservations() {
        struct Sink;
        impl exec::AddressSpace for Sink {
            fn region(
                &mut self, _: u32, _: u32, _: u32, _: u32,
                _: impl FnMut(u32, &mut [u8]) -> Result<(), u32>,
            ) -> Result<(), u32> {
                Ok(())
            }
        }
        let first = 52;
        let second = first + 32;
        for (field, value) in [
            (0, 0),
            (16, 3),
            (36, 0),
            (28, u32::MAX),
            (24, 0x4101),
            (24, 0x4104),
            (first, 2),
            (first + 28, 3),
            (first + 4, 0x101),
            (first + 16, 5),
            (first + 24, 6),
            (second + 24, 7),
            (second + 24, 2),
            (second + 8, 0x4200), // same virtual page as RX code, different rights
            (second + 8, 0x8000_0200),
            (second + 8, vm::START + 0x200),
            (second + 8, 0x7fff_0200),
            (second + 8, 0x200),
            (second + 8, 0xffff_0200),
            (second + 20, u32::MAX),
        ] {
            let mut file = program();
            file[field..field + 4].copy_from_slice(&value.to_le_bytes());
            assert_eq!(
                exec::load(
                    file.len() as u32,
                    |offset, bytes| {
                        let offset = offset as usize;
                        bytes.copy_from_slice(&file[offset..offset + bytes.len()]);
                        Ok(())
                    },
                    &[0; 4],
                    &mut Sink,
                ),
                Err(if field == 0 { exec::ENOEXEC } else { EINVAL }),
                "field {field}, value {value:x}"
            );
        }
    }

    #[test]
    fn exec_reads_noncontiguous_server_pages_and_rolls_back_private_frames() {
        let mut words = vec![0u32; 600 * ENTRIES as usize];
        let base = words.as_mut_ptr() as usize;
        let mut memory = ForkMemory::new();
        memory.configure(8 * PAGE, 600 * PAGE);
        let file = program();
        let args = b"\x01\x00\x01\x00init\x00X=1\x00";
        let req = ExecRequest {
            server_root: PAGE,
            image: 2 * PAGE - 7,
            image_len: file.len() as u32,
            args: 4 * PAGE - 2,
            args_len: args.len() as u32,
            address_limit: RLIM_INFINITY,
        };
        let ram = Ram {
            base,
            limit: memory.limit,
        };
        words[ENTRIES as usize] = 2 * PAGE | 1;
        for (va_page, pa_page) in [(1u32, 4u32), (2, 6), (3, 5), (4, 7)] {
            words[(2 * ENTRIES + va_page) as usize] = pa_page * PAGE | 0x13;
        }
        let write = |pa, data: &[u8]| unsafe {
            ptr::copy_nonoverlapping(data.as_ptr(), ram.word(pa).cast::<u8>(), data.len());
        };
        write(5 * PAGE - 7, &file[..7]);
        write(6 * PAGE, &file[7..]);
        write(6 * PAGE - 2, &args[..2]);
        write(7 * PAGE, &args[2..]);
        let first = unsafe { memory.prepare_exec_in(base, req) }.unwrap();
        assert_eq!(Some(first.arguments.image_hash()), dcpu32_os_abi::profile::image_hash(&file));
        assert_eq!(first.pc, 0x4100);
        assert_eq!(first.sp, 0x8000_0000);
        assert_eq!(first.arguments.as_bytes(), b"init\0");
        let mut state = [0u8; 8];
        ram.copy_user(first.root, 0x6200, &mut state).unwrap();
        assert_eq!(&state, b"rw\0\0\0\0\0\0");
        let mut launch = [0u8; 41];
        ram.copy_user(first.root, first.start_block, &mut launch)
            .unwrap();
        let word = |i| u32::from_le_bytes(launch[i..i + 4].try_into().unwrap());
        assert_eq!(
            [word(0), word(4), word(8), word(12)],
            [1, 1, first.sp + 16, first.sp + 24]
        );
        assert_eq!(
            [word(16), word(20), word(24), word(28)],
            [first.sp + 32, 0, first.sp + 37, 0]
        );
        assert_eq!(&launch[32..], b"init\0X=1\0");

        let flags = 6 * PAGE + 52 + 32 + 24 - 7;
        write(flags, &7u32.to_le_bytes());
        let available = memory.frames.available();
        assert_eq!(
            unsafe { memory.prepare_exec_in(base, req) },
            Err(EINVAL)
        );
        assert_eq!(memory.frames.available(), available);
        ram.copy_user(first.root, 0x4100, &mut state[..4]).unwrap();
        assert_eq!(&state[..4], b"code");
        write(flags, &6u32.to_le_bytes());
        assert_eq!(
            unsafe { memory.prepare_exec_in(base, ExecRequest { address_limit: 16 * PAGE, ..req }) },
            Err(ENOMEM),
        );
        assert_eq!(memory.frames.available(), available);
        let second = unsafe { memory.prepare_exec_in(base, req) }.unwrap();
        assert_ne!(second.root, first.root);
        unsafe { memory.release_process_in(base, first.root) };
        assert_eq!(
            unsafe { memory.prepare_exec_in(base, req) }.unwrap().root,
            first.root
        );
        // The service cannot submit sources from the allocation pool.
        let destination = second.root;
        words[(2 * ENTRIES + 2) as usize] = destination | 0x13;
        assert_eq!(unsafe { memory.prepare_exec_in(base, req) }, Err(EFAULT));

        // A server MMIO mapping or an execute-only page is never a readable file buffer.
        words[(2 * ENTRIES + 2) as usize] = 0xffff_2000 | 0x17;
        assert_eq!(unsafe { memory.prepare_exec_in(base, req) }, Err(EFAULT));
        words[(2 * ENTRIES + 2) as usize] = 6 * PAGE | 0x19;
        assert_eq!(unsafe { memory.prepare_exec_in(base, req) }, Err(EFAULT));

        let image = vm::START;
        let index = (image >> 22) as usize;
        let table = memory.frames.take().unwrap();
        let frame = memory.frames.take().unwrap();
        words[(table / 4) as usize..(table / 4 + ENTRIES) as usize].fill(0);
        words[ENTRIES as usize + index] = table | 1;
        words[(table / 4) as usize] = frame | 0x17;
        write(frame, &file);
        let staged = ExecRequest { image, ..req };
        let loaded = unsafe { memory.prepare_exec_in(base, staged) }.unwrap();
        assert_eq!(loaded.pc, first.pc);
        unsafe { memory.release_process_in(base, loaded.root) };
        let available = memory.frames.available();
        memory.frames.set_shared(frame, true);
        assert_eq!(unsafe { memory.prepare_exec_in(base, staged) }, Err(EFAULT));
        memory.frames.set_shared(frame, false);
        words[(table / 4) as usize] = frame | 0x13;
        assert_eq!(unsafe { memory.prepare_exec_in(base, staged) }, Err(EFAULT));
        words[(table / 4) as usize] = frame | 0x17;
        let tags = memory.frames.allocate_grant_table(table);
        words[(tags / 4) as usize..(tags / 4 + ENTRIES) as usize].fill(0);
        ram.replace_grant(tags, 0, PageGrant::anonymous_alias(true));
        assert_eq!(unsafe { memory.prepare_exec_in(base, staged) }, Err(EFAULT));
        memory.frames.release_grant_table(table);
        // A missing second page fails before allocating a destination.
        assert_eq!(unsafe { memory.prepare_exec_in(base, ExecRequest { image_len: PAGE + 1, ..staged }) }, Err(EFAULT));
        assert_eq!(memory.frames.available(), available);
    }
}
