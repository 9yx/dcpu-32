//! Filters are immutable after installation. Fork and exec retain the chain.
use super::{
    seccomp_filter::{evaluate, valid, Instruction, MAX_INSNS},
    BufferOperation, ChildStatus, Context, Kernel, EX,
};
use dcpu32_os_abi::{capability::SYS_ADMIN, seccomp::*};

const SLOTS: usize = 16;

#[derive(Clone, Copy)]
struct Program {
    insns: [Instruction; MAX_INSNS],
    length: usize,
    previous: Option<u8>,
}
impl Program {
    const EMPTY: Self = Self {
        insns: [Instruction::EMPTY; MAX_INSNS],
        length: 0,
        previous: None,
    };
}
pub(super) struct Programs([Program; SLOTS]);
impl Programs {
    pub const EMPTY: Self = Self([Program::EMPTY; SLOTS]);

    fn contains(&self, mut head: Option<u8>, ancestor: Option<u8>) -> bool {
        while head != ancestor {
            let Some(slot) = head else { return false };
            head = self.0[slot as usize].previous;
        }
        true
    }
}

impl Kernel {
    pub(super) fn check_filter(&mut self, frame: &Context, mut head: Option<u8>) -> bool {
        let mut words = [0; 16];
        words[0] = frame.regs[EX];
        words[1] = AUDIT_ARCH_DCPU32;
        words[2] = frame.pc;
        for (i, &v) in frame.regs[..6].iter().enumerate() {
            words[4 + 2 * i] = v;
        }
        let mut errno = None;
        while let Some(slot) = head {
            let program = &self.filters.0[slot as usize];
            let verdict = evaluate(&program.insns[..program.length], &words);
            match verdict & 0xffff0000 {
                RET_ALLOW => (),
                RET_ERRNO => {
                    errno.get_or_insert((verdict & 0xffff).min(4095));
                }
                _ => {
                    self.terminate(ChildStatus::Killed(dcpu32_os_abi::signal::SIGSYS));
                    return false;
                }
            }
            head = program.previous;
        }
        if let Some(value) = errno {
            if value == 0 {
                self.tasks[self.current].frame.complete(0, 0, [0; 4]);
            } else {
                self.tasks[self.current].error(value);
            }
            return false;
        }
        true
    }

    pub(super) fn install_filter(
        &mut self,
        slot: usize,
        flags: u32,
        address: u32,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) -> Result<u32, u32> {
        if flags & !FILTER_FLAG_TSYNC != 0 {
            return Err(22);
        }
        let task = &self.tasks[slot];
        if !task.no_new_privs && !task.capable(SYS_ADMIN) {
            return Err(13);
        }
        let root = task.frame.root;
        let mut header = [0; 8];
        transfer(BufferOperation::ReadUser {
            root,
            address,
            output: &mut header,
        })?;
        let length = usize::from(u16::from_le_bytes([header[0], header[1]]));
        if length == 0 || length > MAX_INSNS {
            return Err(22);
        }
        let ptr = u32::from_le_bytes(header[4..8].try_into().unwrap());
        let head = task.filter;
        let pid = task.process_id;
        let nnp = task.no_new_privs;
        let mut used = 0u32;
        for t in self.tasks[..self.slot_end].iter().filter(|t| t.alive()) {
            if flags == FILTER_FLAG_TSYNC
                && t.process_id == pid
                && !self.filters.contains(head, t.filter)
            {
                return Ok(t.pid);
            }
            let mut cursor = t.filter;
            while let Some(id) = cursor {
                let bit = 1 << id;
                if used & bit != 0 {
                    break;
                }
                used |= bit;
                cursor = self.filters.0[id as usize].previous;
            }
        }
        let available = (!used).trailing_zeros() as usize;
        if available >= SLOTS {
            return Err(12);
        }
        let program = &mut self.filters.0[available];
        let mut wire = [0; 8 * MAX_INSNS];
        let bytes = &mut wire[..8 * length];
        transfer(BufferOperation::ReadUser {
            root,
            address: ptr,
            output: bytes,
        })?;
        for (insn, raw) in program.insns.iter_mut().zip(bytes.chunks_exact(8)) {
            *insn = Instruction::from_wire(raw);
        }
        if !valid(&program.insns[..length]) {
            return Err(22);
        }
        program.previous = head;
        program.length = length;
        for (idx, t) in self.tasks[..self.slot_end].iter_mut().enumerate() {
            if idx == slot || flags == FILTER_FLAG_TSYNC && t.alive() && t.process_id == pid {
                t.filter = Some(available as u8);
                t.no_new_privs |= nnp;
            }
        }
        Ok(0)
    }

    pub(super) fn seccomp_call(
        &mut self,
        slot: usize,
        operation: u32,
        flags: u32,
        address: u32,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let result = match operation {
            SET_MODE_FILTER => self.install_filter(slot, flags, address, transfer),
            GET_ACTION_AVAIL if flags == 0 => {
                let mut bytes = [0; 4];
                transfer(BufferOperation::ReadUser {
                    root: self.tasks[slot].frame.root,
                    address,
                    output: &mut bytes,
                })
                .and_then(|()| match u32::from_le_bytes(bytes) {
                    RET_ALLOW | RET_ERRNO | RET_KILL_PROCESS => Ok(0),
                    _ => Err(95),
                })
            }
            _ => Err(22),
        };
        match result {
            Ok(value) => self.tasks[slot].frame.complete(0, 0, [value, 0, 0, 0]),
            Err(error) => self.tasks[slot].error(error),
        }
    }
}
