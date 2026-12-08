//! Descriptor readiness and deferred polling. Time and device input are ports.
use super::{Server, INTERNET_POLL_US};
use dcpu32_os_abi::task_slot;
use crate::{
    archive::BlockDevice,
    descriptors::{OpenFile, OPEN_MAX},
    pipe::End,
    protocol::{POLL_EPOLL, POLL_SELECT},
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
    pub(super) epoll: Option<(usize, OpenFile, usize)>, // pinned instance, open file, output bytes
    fds: [PollFd; OPEN_MAX],
}

impl PollRequest {
    pub(super) const fn new() -> Self {
        Self { caller: 0, process: 0, deadline: 0, network_probe: None, count: 0, select: false, epoll: None, fds: [PollFd::new(-1, 0); OPEN_MAX] }
    }

    pub(super) fn entries(&self) -> &[PollFd] {
        &self.fds[..self.count]
    }
}

impl<D: BlockDevice> Server<'_, D> {
    pub(super) fn begin_poll(
        &mut self, slot: usize, process_slot: usize, caller: u32, request: Message, mut put: impl FnMut(u8),
        mut get: impl FnMut() -> Result<Option<u8>, u32>,
    ) -> Option<Message> {
        let len = request[1] as usize;
        let select = request[0] & POLL_SELECT != 0;
        let epoll = request[0] & POLL_EPOLL != 0;
        if epoll {
            if len != 12 || request[3] < 12 || select {
                return Some([EINVAL, 0, 0, 0]);
            }
        } else if !(HEADER..=WIRE_MAX).contains(&len) || (len - HEADER) % ENTRY != 0 {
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
        if epoll {
            let fd = u32::from_le_bytes(wire[8..12].try_into().unwrap());
            let ep = match self.ep_index(process_slot, fd) {
                Ok(ep) => ep,
                Err(errno) => return Some([errno, 0, 0, 0]),
            };
            let file = process.descriptors.get(fd).unwrap();
            self.files.retain(file);
            self.polls[slot].epoll = Some((ep, file, request[3] as usize));
            self.polls[slot].fds[0] = PollFd::new(fd as i32, crate::poll::POLLIN);
        }
        let poll = &mut self.polls[slot];
        poll.deadline = u64::from_le_bytes(wire[..HEADER].try_into().unwrap());
        poll.count = if epoll { 1 } else { count };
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
        if let Some((_, file, _)) = self.polls[slot].epoll.take() {
            self.files.release_io(file);
        }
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
        let waiting = self.poll_waiters & bit != 0;
        let caller = poll.caller;
        let cpu_client = self.deferred_cpu_client;
        let admit = || !waiting || cpu_client(caller);
        let Some(_) = task_slot(poll.process).map(|slot| &self.processes[slot])
            .filter(|process| process.pid == poll.process)
        else {
            if !admit() {
                return None;
            }
            self.clear_poll(slot);
            return Some([EBADF, 0, 0, 0]);
        };
        let deadline = poll.deadline;
        if let Some((ep, _, capacity)) = poll.epoll {
            let caller = poll.caller;
            let result = match self.deliver_epoll(ep, caller, capacity) {
                Ok(0) if deadline == INFINITE => return None,
                Ok(0) => {
                    let clock = if deadline == 0 { Ok(0) } else { *now.get_or_insert_with(self.poll_clock) };
                    match clock {
                        Ok(time) if time < deadline => return None,
                        Ok(_) => Ok(0),
                        Err(errno) => Err(errno),
                    }
                }
                result => result,
            };
            if result == Err(EAGAIN) && self.poll_waiters & bit != 0 {
                return None;
            }
            self.clear_poll(slot);
            return Some(match result {
                Ok(count) => [0, count, 0, 0],
                Err(errno) => [errno, 0, 0, 0],
            });
        }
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
            let events = if !select && events & POLLHUP != 0 { events & !POLLOUT } else { events };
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
                    if !admit() {
                        return None;
                    }
                    self.clear_poll(slot);
                    return Some([errno, 0, 0, 0]);
                }
                Ok(_) => (),
            }
        }
        if !admit() {
            return None;
        }
        let len = (poll.count * 2).max(1);
        let result = (self.copy_caller)(caller, &output[..len]);
        if result == Err(EAGAIN) && waiting {
            // Leave the request attached for the cancellation event.
            cpu_client(0);
            return None;
        }
        self.clear_poll(slot);
        Some(match result {
            Ok(()) => [0, ready, 0, 0],
            Err(errno) => [errno, 0, 0, 0],
        })
    }
}

fn pipe_access_ready(end: End, select: bool) -> i16 {
    // Access through the wrong end fails immediately with EBADF.
    match (select, end) {
        (true, End::Read) => POLLOUT,
        (true, End::Write) => READ_EVENTS,
        _ => 0,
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
                    | pipe_access_ready(fifo.end, select)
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
                let events = files.packet_events(packet);
                events | if select && files.packet_receive_ready(packet, false) { READ_EVENTS } else { 0 }
            } else if let Some((input, output)) = socket.queues {
                files.pipes.socket_events(input, output)
            } else {
                let error = if socket.has_error() { POLLOUT | POLLERR } else { 0 };
                // A disconnected stream returns ENOTCONN without waiting in either direction.
                error | if select { READ_EVENTS | POLLOUT } else { 0 }
            };
            // A broken stream write immediately reports its error in select().
            events
                | if select && socket.has_error() { POLLPRI } else { 0 }
                | if select && events & POLLERR != 0 {
                    POLLOUT
                } else {
                    0
                }
        }
        Ok((OpenFile::Pipe(index, end), None)) => {
            files.pipes.get(index).poll_events(end) | pipe_access_ready(end, select)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::NoDisk;
    use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

    #[test]
    fn deferred_poll_only_admits_ready_completions_and_releases_a_failed_copy() {
        static SELECTED: AtomicU32 = AtomicU32::new(0);
        static RELEASES: AtomicU32 = AtomicU32::new(0);
        static COPIES: AtomicU32 = AtomicU32::new(0);
        static MODE: AtomicU32 = AtomicU32::new(0);
        let mut server = Server::<NoDisk>::new()
            .with_poll_clock(|| Ok(5))
            .with_input_copy(|_, wire| {
                wire.copy_from_slice(&6u64.to_le_bytes());
                Ok(())
            })
            .with_deferred_cpu_client(|pid| {
                if pid == 0 {
                    RELEASES.fetch_add(1, Relaxed);
                } else {
                    SELECTED.store(pid, Relaxed);
                }
                MODE.load(Relaxed) != 0
            })
            .with_buffer_copy(|_pid, events| {
                assert_eq!(events, &[0]);
                COPIES.fetch_add(1, Relaxed);
                if MODE.load(Relaxed) == 1 { Err(EAGAIN) } else { Ok(()) }
            });
        let slot = task_slot(1).unwrap();
        assert_eq!(server.request(1, [crate::protocol::POLL, HEADER as u32, 0, 0], |_| {}, |_| Ok(None)), None);
        assert!(server.has_pending_poll(1));
        assert_eq!(server.next_poll_reply(|_| {}), None);
        assert_eq!(SELECTED.swap(0, Relaxed), 0);

        server.polls[slot].deadline = 5;
        assert_eq!(server.next_poll_reply(|_| {}), None);
        assert!(server.has_pending_poll(1));
        assert_eq!(SELECTED.swap(0, Relaxed), 1);
        assert_eq!(COPIES.load(Relaxed), 0);

        MODE.store(1, Relaxed);
        assert_eq!(server.next_poll_reply(|_| {}), None);
        assert!(server.has_pending_poll(1));
        assert_eq!(SELECTED.swap(0, Relaxed), 1);
        assert_eq!(RELEASES.load(Relaxed), 1);
        assert_eq!(COPIES.load(Relaxed), 1);

        MODE.store(2, Relaxed);
        assert_eq!(server.next_poll_reply(|_| {}), Some((1, [0; 4])));
        assert!(!server.has_pending_poll(1));
        assert_eq!(SELECTED.swap(0, Relaxed), 1);
        assert_eq!(COPIES.load(Relaxed), 2);

        server.polls[slot].caller = 1;
        server.polls[slot].process = 1;
        server.polls[slot].deadline = 0;
        assert_eq!(server.complete_poll(slot, &mut |_| {}, &mut None), Some([0; 4]));
        assert_eq!(SELECTED.load(Relaxed), 0);
        assert_eq!(COPIES.load(Relaxed), 3);
    }
}
