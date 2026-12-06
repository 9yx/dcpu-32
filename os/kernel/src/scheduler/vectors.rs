//! Cursor and ownership checks for scatter/gather IPC windows.

use super::{BufferCopy, Kernel, EFAULT, EINVAL, EX, SERVER};
use dcpu32_os_abi::{
    CALL_READ_VECTOR, CALL_WRITE_VECTOR, IO_BUFFER_MAX, IO_GRANT_SPANS_MAX, IO_VECTOR_MAX,
    POSITIONED_VECTOR, POSITIONED_VECTOR_BYTES, PREFIXED_VECTOR,
};

#[derive(Clone, Copy)]
pub struct VectorSpan {
    pub address: u32,
    pub length: u32,
}

pub struct VectorCopy<'a> {
    pub spans: &'a [VectorSpan],
    pub offset: u32,
    pub count: u32,
    pub client_root: u32,
    pub service_root: u32,
    pub service_address: u32,
    pub to_client: bool,
}

pub enum BufferOperation<'a> {
    Copy(BufferCopy),
    ReadUser { root: u32, address: u32, output: &'a mut [u8] },
    ResolveFutex { root: u32, address: u32, expected: Option<u32>, physical: &'a mut u32 },
    ResolveWord { root: u32, address: u32, expected: Option<u32>, physical: &'a mut u32 },
    CheckWordAlias { root: u32, address_hint: u32, physical: u32 },
    ReleaseWord { root: u32, address: u32, expected: u32, replacement: u32, physical: &'a mut u32 },
    WriteUser { root: u32, address: u32, bytes: &'a [u8] },
    NextUserMap { root: u32, page: u32, output: &'a mut [u32; 6] },
    CgroupMemory{op:u32,slot:usize,parent:usize,arg:u32,output:&'a mut [u32;4]},
    MemoryPages(&'a mut [u32; 2]),
    ProcessPageCounts { root: u32, output: &'a mut [u32; 2] },
    CountUserPages { root: u32, output: &'a mut u32 },
    SharedMappingLeases { root: u32, address: u32, length: u32, invalidate: bool, output: &'a mut u64 },
    BeginMappedWriteSync { leases: u64, roots: &'a [u32], output: &'a mut u64 },
    BeginReleasedWriteSync { leases: u64, output: &'a mut u64 },
    WritableMappingLeases { leases: u64, roots: &'a [u32], output: &'a mut u64 },
    BorrowedPageUsage { lease: u32, first: u32, roots: &'a [u32], output: &'a mut u64 },
    BorrowedRegion { root: u32, address: u32, length: u32, leases: u64, output: &'a mut [u32; 3] },
    BeginActiveWriteSync { roots: &'a [u32], output: &'a mut u64 },
    AcknowledgeMappedWriteTimes { leases: u64 },
    MappedWriteRange { lease: u32, output: &'a mut [u32; 2] },
    Describe { root: u32, address: u32, spans: &'a mut [VectorSpan] },
    Vector(VectorCopy<'a>),
}

#[derive(Clone, Copy)]
pub(super) struct VectorGrant {
    spans: [VectorSpan; IO_GRANT_SPANS_MAX],
    len: usize,
    pub(super) total: u32,
    offset: u32,
    file_offset: Option<u64>,
}

impl VectorGrant {
    pub(super) const EMPTY: Self = Self {
        spans: [VectorSpan { address: 0, length: 0 }; IO_GRANT_SPANS_MAX],
        len: 0,
        total: 0,
        offset: 0,
        file_offset: None,
    };
}

impl Kernel {
    pub(super) fn call_vector(
        &mut self, caller: usize, transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let frame = self.tasks[caller].frame;
        let [_, _, mut address, flags_and_count] = frame.payload();
        let payload_count = (flags_and_count & !(POSITIONED_VECTOR | PREFIXED_VECTOR)) as usize;
        if !(1..=IO_VECTOR_MAX).contains(&payload_count) {
            return self.tasks[caller].error(EINVAL);
        }
        let count = payload_count + usize::from(flags_and_count & PREFIXED_VECTOR != 0);
        let mut grant = VectorGrant { len: count, ..VectorGrant::EMPTY };
        if flags_and_count & POSITIONED_VECTOR != 0 {
            if address == 0 {
                return self.tasks[caller].error(EFAULT);
            }
            let mut prefix = [0; POSITIONED_VECTOR_BYTES];
            if let Err(errno) = transfer(BufferOperation::ReadUser {
                root: frame.root, address, output: &mut prefix,
            }) {
                return self.tasks[caller].error(errno);
            }
            grant.file_offset = Some(u64::from_le_bytes(prefix[..8].try_into().unwrap()));
            address = u32::from_le_bytes(prefix[8..].try_into().unwrap());
        }
        let spans = &mut grant.spans[..count];
        if let Err(errno) = transfer(BufferOperation::Describe { root: frame.root, address, spans }) {
            return self.tasks[caller].error(errno);
        }
        for span in spans {
            let Some(total) = grant.total.checked_add(span.length).filter(|&size| size <= i32::MAX as u32) else {
                return self.tasks[caller].error(EINVAL);
            };
            grant.total = total;
        }
        if grant.spans[..count].iter().any(|span| {
            span.length != 0 && (span.address == 0 || span.address.checked_add(span.length - 1).is_none())
        }) {
            return self.tasks[caller].error(EFAULT);
        }
        self.tasks[caller].vector = grant;
        self.call(SERVER, caller);
    }

    pub(super) fn vector_offset(&mut self, to_client: bool) {
        let Some(caller) = self.transaction_owner() else { return; };
        let wanted = if to_client { CALL_WRITE_VECTOR } else { CALL_READ_VECTOR };
        let task = &self.tasks[caller];
        if task.frame.regs[EX] != wanted {
            return self.tasks[SERVER].error(EINVAL);
        }
        let Some(offset) = task.vector.file_offset else {
            return self.tasks[SERVER].error(EINVAL);
        };
        self.tasks[SERVER].frame.complete(0, 0, [offset as u32, (offset >> 32) as u32, 0, 0]);
    }

    pub(super) fn copy_vector(
        &mut self, caller: usize, to_client: bool, service_address: u32, count: u32,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let client = &self.tasks[caller];
        let grant = &client.vector;
        let wanted = if to_client { CALL_WRITE_VECTOR } else { CALL_READ_VECTOR };
        if client.frame.regs[EX] != wanted || count == 0 || count as usize > IO_BUFFER_MAX
            || count > grant.total - grant.offset
        {
            return self.tasks[SERVER].error(EINVAL);
        }
        let result = transfer(BufferOperation::Vector(VectorCopy {
            spans: &grant.spans[..grant.len],
            offset: grant.offset,
            count,
            client_root: client.frame.root,
            service_root: self.tasks[SERVER].frame.root,
            service_address,
            to_client,
        }));
        match result {
            Ok(()) => {
                self.tasks[caller].vector.offset += count;
                self.tasks[SERVER].frame.complete(0, 0, [0; 4]);
            }
            Err(errno) => self.tasks[SERVER].error(errno),
        }
    }
}
