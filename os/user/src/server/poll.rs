//! Descriptor readiness and deferred polling. Time and device input are ports.
use super::{Server, INTERNET_POLL_US};
use dcpu32_os_abi::task_slot;
use crate::{
    archive::BlockDevice,
    descriptors::{OpenFile, OPEN_MAX},
    pipe::End,
    poll::{PollFd, ALWAYS_EVENTS, ENTRY, HEADER, INFINITE, POLLERR, POLLHUP, POLLNVAL, POLLOUT, POLLPRI,
           READ_EVENTS, WIRE_MAX},
    EAGAIN, EBADF, EINVAL, Message,
};

pub(super) struct PollRequest {
    pub(super) caller: u32,
    pub(super) process: u32,
    deadline: u64,
    network_probe: Option<u64>,
    count: usize,
    select: bool,
    fds: [PollFd; OPEN_MAX],
}

impl PollRequest {
    pub(super) const fn new() -> Self {
        Self { caller: 0, process: 0, deadline: 0, network_probe: None, count: 0, select: false, fds: [PollFd::new(-1, 0); OPEN_MAX] }
    }

    pub(super) fn entries(&self) -> &[PollFd] {
        &self.fds[..self.count]
    }
}

impl<D: BlockDevice> Server<'_, D> {
    pub(super) fn begin_poll(
        &mut self, slot: usize, process_slot: usize, caller: u32, len: usize, select: bool, mut put: impl FnMut(u8),
        mut get: impl FnMut() -> Result<Option<u8>, u32>,
    ) -> Option<Message> {
        if !(HEADER..=WIRE_MAX).contains(&len) || (len - HEADER) % ENTRY != 0 {
            return Some([EINVAL, 0, 0, 0]);
        }
        let process = &self.processes[process_slot];
        let count = (len - HEADER) / ENTRY;
        if !select && count > process.descriptors.open_limit().rlim_cur as usize {
            return Some([EINVAL, 0, 0, 0]);
        }
        let mut wire = [0; WIRE_MAX];
        if let Err(errno) = (self.copy_input)(caller, &mut wire[..len]) {
            return Some([errno, 0, 0, 0]);
        }
        let poll = &mut self.polls[slot];
        poll.deadline = u64::from_le_bytes(wire[..HEADER].try_into().unwrap());
        poll.count = count;
        poll.select = select;
        let mut terminal = false;
        for (item, entry) in poll.fds.iter_mut().zip(wire[HEADER..len].chunks_exact(ENTRY)) {
            let fd = i32::from_le_bytes(entry[..4].try_into().unwrap());
            let events = i16::from_le_bytes([entry[4], entry[5]]);
            *item = PollFd::new(fd, events);
            if select || events & READ_EVENTS != 0 {
                let file = process.descriptors.get(fd as u32);
                if select && file.is_err() {
                    return Some([EBADF, 0, 0, 0]);
                }
                terminal |= events & READ_EVENTS != 0
                    && file.ok().and_then(|file| self.files.terminal_access(file))
                        .is_some_and(|(readable, _)| readable);
            }
        }
        poll.caller = caller;
        poll.process = process.pid;
        let bit = 1 << slot;
        if terminal {
            self.terminal_pollers |= bit;
            if let Err(errno) = self.terminal.poll_input(&mut get) {
                self.clear_poll(slot);
                return Some([errno, 0, 0, 0]);
            }
        }
        let reply = self.complete_poll(slot, &mut put, &mut None);
        if reply.is_none() {
            self.poll_waiters |= bit;
        }
        reply
    }

    pub(super) fn clear_poll(&mut self, slot: usize) -> bool {
        let bit = 1 << slot;
        let waiting = self.poll_waiters & bit != 0;
        self.poll_waiters &= !bit;
        self.terminal_pollers &= !bit;
        self.polls[slot].caller = 0;
        self.polls[slot].process = 0;
        self.polls[slot].network_probe = None;
        waiting
    }

    pub(super) fn clear_process_polls(&mut self, process: u32) {
        let mut waiters = self.poll_waiters;
        while waiters != 0 {
            let slot = waiters.trailing_zeros() as usize;
            waiters &= waiters - 1;
            if self.polls[slot].process == process {
                self.clear_poll(slot);
            }
        }
    }

    pub fn has_pending_poll(&self, caller: u32) -> bool {
        task_slot(caller).is_some_and(|slot| {
            self.polls[slot].caller == caller && self.poll_waiters & (1 << slot) != 0
        })
    }

    pub fn poll_deadline(&self) -> Option<u64> {
        let mut waiters = self.poll_waiters;
        let mut deadline = INFINITE;
        while waiters != 0 {
            let slot = waiters.trailing_zeros() as usize;
            waiters &= waiters - 1;
            let poll = &self.polls[slot];
            deadline = deadline.min(poll.deadline).min(poll.network_probe.unwrap_or(INFINITE));
        }
        (deadline != INFINITE).then_some(deadline)
    }

    pub fn next_poll_reply(&mut self, mut put: impl FnMut(u8)) -> Option<(u32, Message)> {
        if let Some(reply)=self.next_ring_reply(&mut put){return Some(reply)}
        self.refresh_linux(&mut put);
        if let Some(reply)=self.next_linux_reply() {return Some(reply);}
        let mut waiters = self.poll_waiters;
        let mut now = None;
        while waiters != 0 {
            let slot = waiters.trailing_zeros() as usize;
            waiters &= waiters - 1;
            let caller = self.polls[slot].caller;
            if let Some(reply) = self.complete_poll(slot, &mut put, &mut now) {
                return Some((caller, reply));
            }
        }
        None
    }

    fn complete_poll(
        &mut self, slot: usize, put: &mut impl FnMut(u8), now: &mut Option<Result<u64, u32>>,
    ) -> Option<Message> {
        let bit = 1 << slot;
        let terminal_events = if self.terminal_pollers & bit != 0 {
            let (eligible, denied) = (self.terminal_readers)(bit);
            if denied & bit != 0 {
                POLLERR
            } else if eligible & bit != 0 && self.terminal.readable(put) {
                READ_EVENTS
            } else {
                0
            }
        } else {
            0
        };
        let poll = &self.polls[slot];
        let Some(_) = task_slot(poll.process).map(|slot| &self.processes[slot])
            .filter(|process| process.pid == poll.process)
        else {
            self.clear_poll(slot);
            return Some([EBADF, 0, 0, 0]);
        };
        let deadline = poll.deadline;
        let select = poll.select;
        let terminal_write = if self.terminal.output_stopped() { 0 } else { POLLOUT };
        let extras = if select { 0 } else { ALWAYS_EVENTS };
        let mut output = [0; OPEN_MAX * 2];
        let mut ready = 0;
        let mut network_events = [None; 32];
        let mut watches_network = false;
        for (item, bytes) in poll.entries().iter().zip(output.chunks_exact_mut(2)) {
            let events = (if item.fd < 0 {
                0
            } else {
                let table = self.fd_groups.storage(poll.caller, poll.process);
                let file = self.processes[table].descriptors.get(item.fd as u32);
                if let Some(events)=file.ok().and_then(|f|self.rings.readiness(f,&mut self.fs)){events}
                else if let Some(id) = file.ok().and_then(|f| self.files.linux_id(f)) {
                    self.linux.events(id, poll.caller, self.poll_clock,&self.fs.notices)
                } else {
                    file_events(file, &mut self.files, &mut self.fs, &mut self.network, select,
                        terminal_events, terminal_write, &mut network_events, &mut watches_network)
                }
            }) & (item.events | extras);
            bytes.copy_from_slice(&events.to_le_bytes());
            ready += u32::from(events != 0);
        }
        if ready == 0 && deadline != 0 {
            if deadline == INFINITE && !watches_network {
                return None;
            }
            match *now.get_or_insert_with(self.poll_clock) {
                Ok(time) if time < deadline => {
                    self.polls[slot].network_probe = watches_network
                        .then(|| time.saturating_add(INTERNET_POLL_US));
                    return None;
                },
                Err(errno) => {
                    self.clear_poll(slot);
                    return Some([errno, 0, 0, 0]);
                }
                Ok(_) => (),
            }
        }
        let len = (poll.count * 2).max(1);
        let result = (self.copy_caller)(poll.caller, &output[..len]);
        if result == Err(EAGAIN) && self.poll_waiters & bit != 0 {
            // The kernel has queued a cancellation; leave it attached for that event.
            return None;
        }
        self.clear_poll(slot);
        Some(match result {
            Ok(()) => [0, ready, 0, 0],
            Err(errno) => [errno, 0, 0, 0],
        })
    }
}

pub(super) fn file_events<D: BlockDevice>(
    file: Result<OpenFile, u32>,
    files: &mut crate::descriptors::OpenFiles,
    fs: &mut crate::filesystem::FileSystem<'_, D>,
    network: &mut Option<&mut dyn super::NetworkPort>,
    select: bool,
    terminal_events: i16,
    terminal_write: i16,
    network_events: &mut [Option<i16>; 32],
    watches_network: &mut bool,
) -> i16 {
    match file.map(|file| (file, files.terminal_access(file))) {
        Err(_) => POLLNVAL,
        Ok((_, Some((readable, writable)))) => {
            let input = match (readable, select) {
                (true, true) if terminal_events & POLLERR != 0 => READ_EVENTS,
                (true, _) => terminal_events,
                (false, true) => READ_EVENTS,
                (false, false) => 0,
            };
            let output = if writable {
                terminal_write
            } else if select {
                POLLOUT
            } else {
                0
            };
            input | output
        }
        Ok((OpenFile::Filesystem(index), None)) => {
            let file = files.file(index);
            if let Some(fifo) = file.fifo {
                files.pipes.get(fifo.queue).fifo_events(fifo.end)
            } else if let Some(mut events) = fs.pty_poll(file.node) {
                if !file.can_read() {
                    events &= !READ_EVENTS;
                }
                if !file.can_write() {
                    events &= !POLLOUT;
                } else if events & POLLHUP != 0 {
                    // Writes to a disconnected PTY fail with EIO.
                    events |= POLLERR;
                }
                if select {
                    // EOF and immediate read/write errors cannot block select().
                    if !file.can_read() || events & (POLLERR | POLLHUP) != 0 {
                        events |= READ_EVENTS;
                    }
                    if !file.can_write() || events & (POLLERR | POLLHUP) != 0 {
                        events |= POLLOUT;
                    }
                }
                events
            } else if let Some(events) =
                fs.user_message_poll(file.node, file.can_read(), file.can_write())
            {
                events
                    | if select && events & (POLLERR | POLLHUP) != 0 {
                        READ_EVENTS
                    } else {
                        0
                    }
            } else {
                READ_EVENTS | POLLOUT | if select { POLLPRI } else { 0 }
            }
        }
        Ok((OpenFile::Console(..), None)) => unreachable!("console access mode"),
        Ok((OpenFile::Socket(index), None)) if files.socket(index).internet.is_some() => {
            let handle = files.socket(index).internet.unwrap();
            *watches_network = true;
            let events = *network_events[handle as usize].get_or_insert_with(|| {
                network
                    .as_mut()
                    .and_then(|network| network.events(handle).ok())
                    .unwrap_or(POLLERR | POLLHUP)
            });
            let select_error = select && events & POLLERR != 0;
            let select_closed = select && events & (POLLERR | POLLHUP) != 0;
            events
                | if select_error { POLLPRI } else { 0 }
                | if select_closed {
                    READ_EVENTS | POLLOUT
                } else {
                    0
                }
        }
        Ok((OpenFile::Socket(index), None)) => {
            let socket = *files.socket(index);
            let events = if socket.is_listening() {
                if socket.has_pending() {
                    READ_EVENTS
                } else {
                    0
                }
            } else if files.connecting(index) {
                0
            } else if let Some(packet) = files.packet_id(index) {
                files.packet_events(packet)
            } else if socket.has_error() {
                POLLOUT | POLLERR
            } else if let Some((input, output)) = socket.queues {
                files.pipes.socket_events(input, output)
            } else {
                0
            };
            // A broken stream write immediately reports its error in select().
            events
                | if select && events & POLLERR != 0 {
                    POLLOUT
                } else {
                    0
                }
        }
        Ok((OpenFile::Pipe(index, end), None)) => {
            let events = files.pipes.get(index).poll_events(end);
            events
                | match (select, end) {
                    (true, End::Read) => POLLOUT,
                    (true, End::Write) => READ_EVENTS,
                    _ => 0,
                }
        }
    }
}
