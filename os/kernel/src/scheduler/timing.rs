//! Attribute the time between trapping into the kernel and resuming a user thread.
//! Each interval belongs to one category at a time, including delegated service CPU.
use super::{profile::SESSIONS, BufferOperation, Context, Kernel, State, A, B, EX};
use dcpu32_os_abi::{
    profile::{Sample, EVENT_TRAP, EVENT_POSIX, EVENT_PREEMPT, EVENT_IN_PROGRESS, PARTIAL}, CALL_EXCHANGE_BUFFER, CALL_READ_BUFFER, CALL_READ_VECTOR, CALL_WRITE_BUFFER,
    CALL_WRITE_VECTOR, MASKED_EXCHANGE_BUFFER, MASKED_POSIX_CALL, MAX_TASKS, SERVER_PID,
};

#[derive(Clone, Copy)]
enum Charge { System, Ipc, Ready, Blocked, InterruptEntry }

#[derive(Clone, Copy)]
struct Interval {
    tid: u32,
    image: u32,
    last: u64,
    charge: Charge,
    micros: [u64; 4],
    sample: Sample,
}

impl Interval {
    fn advance(&mut self, now: u64) {
        // The supervisor handling an interrupt has not yet selected another
        // task. Count a preemption only from that later dispatch boundary.
        if !matches!(self.charge, Charge::InterruptEntry) {
            let n = &mut self.micros[self.charge as usize];
            *n = n.saturating_add(now.saturating_sub(self.last));
        }
        self.last = now;
    }

    fn result(mut self) -> Sample {
        let [system, ipc, ready, blocked] = self.micros.map(|us| [us as u32, (us >> 32) as u32]);
        self.sample.system_us = system;
        self.sample.ipc_us = ipc;
        self.sample.ready_us = ready;
        self.sample.blocked_us = blocked;
        self.sample
    }
}

pub(super) struct Intervals {
    by_session: [SessionIntervals; SESSIONS],
    now: u64,
}
struct SessionIntervals {
    slots: [Option<Interval>; MAX_TASKS],
    pending: dcpu32_os_abi::process::TaskMask,
    seed: bool,
}
impl SessionIntervals {
    const EMPTY: Self = Self { slots: [None; MAX_TASKS], pending: 0, seed: false };
    fn put(&mut self, slot: usize, interval: Interval) {
        self.slots[slot] = Some(interval);
        self.pending |= 1 << slot;
    }
    fn take(&mut self, slot: usize) -> Option<Interval> {
        self.pending &= !(1 << slot);
        self.slots[slot].take()
    }
}
impl Intervals {
    pub(super) const EMPTY: Self = Self { by_session: [const { SessionIntervals::EMPTY }; SESSIONS], now: 0 };
    pub(super) fn open(&mut self, session: usize, seed: bool) {
        let spans = &mut self.by_session[session];
        while spans.pending != 0 { spans.take(spans.pending.trailing_zeros() as usize); }
        spans.seed = seed;
    }
}

fn operation(frame: &Context, syscall: bool) -> (u32, u32) {
    if !syscall { return (EVENT_PREEMPT, 0); }
    let trap = frame.regs[EX];
    if matches!(trap, MASKED_POSIX_CALL | MASKED_EXCHANGE_BUFFER)
        || (frame.regs[A] == SERVER_PID && matches!(trap, 1 | CALL_EXCHANGE_BUFFER | CALL_READ_BUFFER
            | CALL_READ_VECTOR | CALL_WRITE_BUFFER | CALL_WRITE_VECTOR)) {
        (EVENT_POSIX, frame.regs[B])
    } else {
        (EVENT_TRAP, trap)
    }
}

impl Kernel {
    pub(super) fn timing_uses_module(&self, key: u32) -> bool {
        self.timings.by_session.iter().any(|spans| spans.slots.iter().flatten()
            .any(|entry| entry.sample.modules.contains(&key)))
    }

    pub fn timing_enabled(&self) -> bool {
        self.profile_timing_active() || self.timings.by_session.iter().any(|s| s.pending != 0)
    }

    fn timing_interval(&self, slot: usize, now: u64, sample: Sample, charge: Charge) -> Interval {
        Interval { tid: self.tasks[slot].pid, image: sample.image_id, last: now, charge, micros: [0; 4], sample }
    }

    pub fn timing_enter(&mut self, now: u64, syscall: bool, frame: &Context,
                        mut transfer: impl FnMut(BufferOperation<'_>) -> Result<(), u32>) {
        self.timings.now = now;
        let running = self.current;
        let billed = self.service_client(running).unwrap_or(running);
        for spans in &mut self.timings.by_session {
            if let Some(interval) = &mut spans.slots[billed] {
                interval.advance(now);
                if syscall { interval.charge = Charge::System; }
            }
        }
        if !self.profile_timing_observed(running) { return; }
        let mut sample = self.profile_snapshot(running, frame, &mut transfer);
        (sample.event, sample.operation) = operation(frame, syscall);
        let charge = if syscall { Charge::System } else { Charge::InterruptEntry };
        let interval = self.timing_interval(running, now, sample, charge);
        for i in 0..SESSIONS {
            if self.profile_timing_subject(i, running) { self.timings.by_session[i].put(running, interval); }
        }
    }

    fn timing_valid(&self, session: usize, slot: usize) -> bool {
        let task = &self.tasks[slot];
        self.timings.by_session[session].slots[slot].as_ref().is_some_and(|span|
            task.thread_alive() && span.tid == task.pid && self.profile_timing_subject(session, slot)
                && span.image == self.profile_image_id(slot))
    }

    fn timing_finish_partial(&mut self, session: usize, slot: usize) {
        let valid = self.timing_valid(session, slot);
        let mut span = self.timings.by_session[session].take(slot).unwrap();
        if valid {
            span.advance(self.timings.now);
            span.sample.event |= PARTIAL;
            self.profile_publish_to(session, slot, &span.result());
        }
    }

    /// The stop trap's entry clock clips each still outstanding operation to
    /// this observer's window. Other observers retain their own start times.
    pub(super) fn timing_stop(&mut self, session: usize) {
        while self.timings.by_session[session].pending != 0 {
            let slot = self.timings.by_session[session].pending.trailing_zeros() as usize;
            self.timing_finish_partial(session, slot);
        }
    }

    /// No return to this callsite is possible after exit or image replacement.
    pub(super) fn timing_end_image(&mut self, pid: u32) {
        for i in 0..SESSIONS {
            let mut pending = self.timings.by_session[i].pending;
            while pending != 0 {
                let slot = pending.trailing_zeros() as usize;
                pending &= pending - 1;
                if self.tasks[slot].process_id == pid { self.timing_finish_partial(i, slot); }
            }
        }
    }

    fn timing_charge(&self, slot: usize, service: Option<usize>) -> Charge {
        let task = &self.tasks[slot];
        if service == Some(slot) { Charge::System }
        else if task.runnable() { Charge::Ready }
        else if matches!(task.state, State::Sending | State::Receiving(_) | State::AwaitingReply
                          | State::DeferredReply { .. }) { Charge::Ipc }
        else { Charge::Blocked }
    }

    pub fn timing_dispatch(&mut self, now: u64, resumed: bool,
                           mut transfer: impl FnMut(BufferOperation<'_>) -> Result<(), u32>) {
        self.timings.now = now;
        let service = if resumed { self.service_client(self.current) } else { None };
        for i in 0..SESSIONS {
            if core::mem::take(&mut self.timings.by_session[i].seed) {
                for slot in 0..self.slot_end {
                    let task = &self.tasks[slot];
                    if !task.thread_alive() || (resumed && slot == self.current)
                        || !self.profile_timing_subject(i, slot) || self.timings.by_session[i].slots[slot].is_some() { continue; }
                    // Capture now, after attachment, using precisely this observer's start.
                    let mut sample = self.profile_snapshot(slot, &task.frame, &mut transfer);
                    (sample.event, sample.operation) = if task.runnable() { (EVENT_PREEMPT, 0) }
                        else if matches!(task.state, State::Sending | State::AwaitingReply | State::DeferredReply { .. } | State::Sleeping) {
                            operation(&task.frame, true)
                        } else { (EVENT_IN_PROGRESS, 0) }; // Saved registers need not describe the original request.
                    sample.event |= PARTIAL;
                    let interval = self.timing_interval(slot, now, sample, self.timing_charge(slot, service));
                    self.timings.by_session[i].put(slot, interval);
                }
            }
            let mut pending = self.timings.by_session[i].pending;
            while pending != 0 {
                let slot = pending.trailing_zeros() as usize;
                pending &= pending - 1;
                if !self.timing_valid(i, slot) {
                    self.timings.by_session[i].take(slot);
                    continue;
                }
                let charge = self.timing_charge(slot, service);
                let interval = self.timings.by_session[i].slots[slot].as_mut().unwrap();
                interval.advance(now);
                if resumed && slot == self.current {
                    let interval = self.timings.by_session[i].take(slot).unwrap();
                    if interval.sample.event != EVENT_PREEMPT || interval.micros[Charge::Ready as usize] != 0 {
                        self.profile_publish_to(i, slot, &interval.result());
                    }
                } else {
                    interval.charge = charge;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delegated_execution_and_waits_are_disjoint_across_clock_wrap() {
        let start = u64::from(u32::MAX) - 5;
        let mut call = Interval { tid: 1, image: 3, last: start, charge: Charge::System,
            micros: [0; 4], sample: Sample::EMPTY };
        for (elapsed, next) in [(12, Charge::Ipc), (27, Charge::System), (33, Charge::Ready),
                                (39, Charge::Blocked), (48, Charge::System)] {
            call.advance(start + elapsed);
            call.charge = next;
        }
        let sample = call.result();
        assert_eq!((sample.system_us, sample.ipc_us, sample.ready_us, sample.blocked_us),
                   ([18, 0], [15, 0], [6, 0], [9, 0]));
    }

    #[test]
    fn pipe_call_charges_server_cycles_and_splits_wait_from_ready_delay() {
        use super::super::{CLIENT, SERVER, SP};
        use dcpu32_os_abi::profile::{ATTACH, READ, TIMING};

        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0], [0x2000, 0, 0], [0x3000, 0, 0]], 0);
        let target = 2;
        let pid = kernel.tasks[target].pid;
        kernel.tasks[CLIENT].frame.complete(ATTACH, pid, [TIMING, 0, 0, 0]);
        kernel.attach_profile(CLIENT);
        assert!(kernel.profile_timing_observed(target));

        let mut frame = kernel.tasks[target].frame;
        frame.regs[EX] = 1;
        frame.regs[A] = SERVER_PID;
        frame.regs[B] = 6;
        frame.regs[SP] = 0x8000;
        frame.pc = 0x100;
        kernel.current = target;
        kernel.timing_enter(0, true, &frame, |op| {
            let BufferOperation::ReadUser { output, .. } = op else { unreachable!() };
            output.fill(0x55);
            Ok(())
        });
        kernel.current = SERVER;
        kernel.tasks[target].state = State::AwaitingReply;
        kernel.reply_owner[SERVER] = Some(target);
        kernel.timing_dispatch(3, true, |_| unreachable!());
        kernel.timing_enter(12, true, &frame, |_| unreachable!());
        kernel.reply_owner[SERVER] = None;
        kernel.tasks[target].state = State::DeferredReply { restart: true };
        kernel.current = CLIENT;
        kernel.timing_dispatch(14, true, |_| unreachable!());
        kernel.tasks[target].state = State::Ready;
        kernel.timing_dispatch(34, true, |_| unreachable!());
        kernel.current = target;
        kernel.timing_dispatch(39, true, |_| unreachable!());
        kernel.tasks[CLIENT].frame.complete(READ, pid, [0x8000, 0, 0, 0]);
        let mut sample = Sample::EMPTY;
        kernel.read_profile(CLIENT, &mut |op| {
            let BufferOperation::WriteUser { bytes, .. } = op else { unreachable!() };
            sample.as_bytes_mut().copy_from_slice(bytes);
            Ok(())
        });
        assert_eq!((sample.pid, sample.tid, sample.event, sample.operation, sample.pc), (pid, pid, 2, 6, 0x100));
        assert_eq!((sample.stack_len, sample.stack[0]), (dcpu32_os_abi::profile::DEFAULT_STACK_WORDS as u32, 0x55555555));
        assert_eq!((sample.system_us, sample.ipc_us, sample.ready_us, sample.blocked_us),
                   ([14, 0], [20, 0], [5, 0], [0, 0]));
    }

    #[test]
    fn attaching_to_blocked_task_clips_each_session_to_its_own_window() {
        use super::super::{CLIENT, SP};
        use dcpu32_os_abi::profile::{ATTACH, PARTIAL, READ, STOP, TIMING};

        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0], [0x2000, 0, 0], [0x3000, 0, 0], [0x4000, 0, 0]], 0);
        let target = 2;
        let other_observer = 3;
        let pid = kernel.tasks[target].pid;
        kernel.tasks[target].state = State::Sleeping;
        kernel.tasks[target].frame.regs[EX] = dcpu32_os_abi::CLOCK_SLEEP_US;
        kernel.tasks[target].frame.regs[SP] = 0x8000;
        kernel.tasks[target].frame.pc = 0x124;
        for (start, observer, contents) in [(50, CLIENT, 0x11), (90, other_observer, 0x22)] {
            kernel.current = observer;
            kernel.tasks[observer].frame.complete(ATTACH, pid, [TIMING, 1, 0, 0]);
            kernel.attach_profile(observer);
            kernel.timing_dispatch(start, true, |op| {
                let BufferOperation::ReadUser { output, .. } = op else { unreachable!() };
                output.fill(contents);
                Ok(())
            });
        }
        // The first collector detaches while the other continues.
        kernel.current = CLIENT;
        kernel.timing_enter(130, true, &Context::EMPTY, |_| unreachable!());
        kernel.tasks[CLIENT].frame.complete(STOP, pid, [0; 4]);
        kernel.stop_profile(CLIENT);
        kernel.tasks[target].state = State::Ready;
        kernel.current = target;
        kernel.timing_dispatch(150, true, |_| unreachable!());
        for (observer, us, first_word) in [(CLIENT, 80, 0x11111111), (other_observer, 60, 0x22222222)] {
            kernel.tasks[observer].frame.complete(READ, pid, [0x8000, 0, 0, 0]);
            let mut sample = Sample::EMPTY;
            kernel.read_profile(observer, &mut |op| {
                let BufferOperation::WriteUser { bytes, .. } = op else { unreachable!() };
                sample.as_bytes_mut().copy_from_slice(bytes);
                Ok(())
            });
            assert_eq!(sample.event, 1 | PARTIAL);
            assert_eq!(sample.operation, dcpu32_os_abi::CLOCK_SLEEP_US);
            assert_eq!(sample.blocked_us, [us, 0]);
            assert_eq!(sample.stack[0], first_word);
            assert_eq!(sample.stack_len, 1);
        }
    }

    #[test]
    fn only_posix_endpoints_translate_the_first_payload_word_to_an_operation() {
        let mut f = Context::EMPTY;
        f.regs[EX] = CALL_READ_VECTOR;
        f.regs[A] = SERVER_PID;
        f.regs[B] = 211;
        assert_eq!(operation(&f, true), (2, 211));
        f.regs[A] = 7;
        assert_eq!(operation(&f, true), (1, CALL_READ_VECTOR));
        f.regs[EX] = MASKED_EXCHANGE_BUFFER;
        assert_eq!(operation(&f, true), (2, 211));
        assert_eq!(operation(&f, false), (3, 0));
    }
}
