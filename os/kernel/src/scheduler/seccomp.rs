//! Filters are immutable after installation. Fork and exec retain the chain.
use super::{
    seccomp_filter::{evaluate, valid, Instruction, MAX_INSNS},
    BufferOperation, ChildStatus, Context, Kernel, VmRequest, EX,
};
use dcpu32_os_abi::{capability::SYS_ADMIN, seccomp::*};

const SLOTS: usize = 16;

#[derive(Clone, Copy)]
struct Program {
    insns: [Instruction; MAX_INSNS],
    length: usize,
    previous: Option<u8>,
    listener: Option<u32>,
    audit: bool,
}
impl Program {
    const EMPTY: Self = Self {
        insns: [Instruction::EMPTY; MAX_INSNS],
        length: 0,
        previous: None,
        listener: None,
        audit: false,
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

// Audit output is best effort. A full ring counts losses without blocking the syscall.
pub(super) struct AuditQueue {
    records: [(u32, u32); super::MAX_TASKS],
    head: usize,
    count: usize,
    dropped: u32,
}

impl AuditQueue {
    pub(super) const EMPTY: Self = Self {
        records: [(0, 0); super::MAX_TASKS], head: 0, count: 0, dropped: 0,
    };
    fn push(&mut self, tid: u32, syscall: u32) {
        if self.count == self.records.len() {
            self.dropped = self.dropped.saturating_add(1);
            return;
        }
        let tail = (self.head + self.count) % self.records.len();
        self.records[tail] = (tid, syscall);
        self.count += 1;
    }

    pub(super) fn pop(&mut self) -> Option<[u32; 4]> {
        if self.count == 0 { return None; }
        let (tid, syscall) = self.records[self.head];
        self.head = (self.head + 1) % self.records.len();
        self.count -= 1;
        Some([tid, dcpu32_os_abi::EVENT_SECCOMP_LOG, syscall, core::mem::take(&mut self.dropped)])
    }
}

impl Kernel {
    pub(super) fn close_listener(&mut self, listener: u32) {
        for program in &mut self.filters.0 {
            if program.listener == Some(listener) { program.listener = None; }
        }
    }

    pub(super) fn listener_program(&self, listener: u32) -> Option<u8> {
        self.filters.0.iter().position(|p| p.listener == Some(listener)).map(|i| i as u8)
    }

    pub(super) fn listener_has_tasks(&self, listener: u32) -> bool {
        self.listener_program(listener).is_some_and(|program| self.tasks[..self.slot_end].iter()
            .any(|task| task.thread_alive() && self.filters.contains(task.filter, Some(program))))
    }

    pub(super) fn check_filter(&mut self, frame: &Context, mut head: Option<u8>,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
        virtual_memory: &mut impl FnMut(VmRequest) -> Result<u32, u32>) -> bool {
        let mut words = [0; 16];
        words[0] = frame.regs[EX];
        words[1] = AUDIT_ARCH_DCPU32;
        words[2] = frame.pc;
        for (i, &v) in frame.regs[..6].iter().enumerate() {
            words[4 + 2 * i] = v;
        }
        let mut selected = RET_ALLOW;
        let mut listener = None;
        let mut audit = false;
        while let Some(slot) = head {
            let program = &self.filters.0[slot as usize];
            let verdict = evaluate(&program.insns[..program.length], &words);
            let action = verdict & 0xffff0000;
            if !matches!(action, RET_KILL_THREAD | RET_TRAP | RET_ERRNO | RET_USER_NOTIF | RET_TRACE | RET_LOG | RET_ALLOW) {
                if program.audit {
                    self.seccomp_audit.push(self.tasks[self.current].pid, words[0]);
                    self.wake_posix_receiver();
                }
                self.terminate(ChildStatus::Killed(dcpu32_os_abi::signal::SIGSYS));
                return false;
            }
            if action < (selected & 0xffff0000) {
                selected = verdict;
                listener = program.listener;
                audit = program.audit;
            }
            head = program.previous;
        }
        if audit || selected & 0xffff0000 == RET_LOG {
            self.seccomp_audit.push(self.tasks[self.current].pid, words[0]);
            self.wake_posix_receiver();
        }
        match selected & 0xffff0000 {
            RET_ALLOW => return true,
            RET_LOG => return true,
            RET_USER_NOTIF => self.wait_for_listener(listener),
            RET_KILL_THREAD => {
                let slot = self.current;
                if let Some(sibling) = self.sibling_thread(slot) {
                    self.thread_exit_process[slot] = self.tasks[slot].process_id;
                    // A missing stack mapping cannot turn a fatal verdict into a return.
                    let _ = self.release_thread_stack(slot, virtual_memory);
                    self.retire_thread(slot, sibling, 0);
                    self.wake_posix_receiver();
                } else {
                    self.terminate(ChildStatus::Killed(dcpu32_os_abi::signal::SIGSYS));
                }
            }
            RET_TRAP => self.seccomp_trap(words[0], selected & 0xffff, &mut |root, address, bytes| {
                transfer(BufferOperation::WriteUser { root, address, bytes })
            }),
            RET_TRACE => self.tasks[self.current].error(38), // No ptrace tracer attached.
            _ => {
                let errno = (selected & 0xffff).min(4095);
                if errno == 0 { self.tasks[self.current].frame.complete(0, 0, [0; 4]); }
                else { self.tasks[self.current].error(errno); }
            }
        }
        false
    }

    pub(super) fn install_filter(
        &mut self,
        slot: usize,
        flags: u32,
        address: u32,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) -> Result<u32, u32> {
        self.install_filter_with_listener(slot, flags, address, transfer, None)
    }

    pub(super) fn install_filter_with_listener(
        &mut self,
        slot: usize,
        flags: u32,
        address: u32,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
        listener: Option<u32>,
    ) -> Result<u32, u32> {
        if listener.is_some() {
            let mut cursor = self.tasks[slot].filter;
            while let Some(index) = cursor {
                let program = &self.filters.0[index as usize];
                if program.listener.is_some() { return Err(16); }
                cursor = program.previous;
            }
        }
        if flags & !(FILTER_FLAG_TSYNC | FILTER_FLAG_LOG) != 0 {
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
        let mut used = self.filters.0.iter().enumerate().fold(0u32, |bits, (i, p)| {
            if p.listener.is_some() { bits | 1 << i } else { bits }
        });
        for t in self.tasks[..self.slot_end].iter().filter(|t| t.alive()) {
            if flags & FILTER_FLAG_TSYNC != 0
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
        program.listener = listener;
        program.audit = flags & FILTER_FLAG_LOG != 0;
        program.length = length;
        for (idx, t) in self.tasks[..self.slot_end].iter_mut().enumerate() {
            if idx == slot || flags & FILTER_FLAG_TSYNC != 0 && t.alive() && t.process_id == pid {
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
            GET_NOTIF_SIZES if flags == 0 => {
                let mut bytes = [0; 6];
                for (field, size) in bytes.chunks_exact_mut(2).zip([NOTIF_BYTES, RESPONSE_BYTES, DATA_BYTES]) {
                    field.copy_from_slice(&(size as u16).to_le_bytes());
                }
                transfer(BufferOperation::WriteUser { root: self.tasks[slot].frame.root, address, bytes: &bytes }).map(|()| 0)
            }
            GET_ACTION_AVAIL if flags == 0 => {
                let mut bytes = [0; 4];
                transfer(BufferOperation::ReadUser {
                    root: self.tasks[slot].frame.root,
                    address,
                    output: &mut bytes,
                })
                .and_then(|()| match u32::from_le_bytes(bytes) {
                    RET_ALLOW | RET_LOG | RET_TRACE | RET_USER_NOTIF | RET_ERRNO | RET_TRAP | RET_KILL_THREAD | RET_KILL_PROCESS => Ok(0),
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
