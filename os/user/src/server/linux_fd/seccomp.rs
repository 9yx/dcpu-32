//! POSIX file ownership, caller copy grants and blocking notification receivers.
use super::*;
use dcpu32_os_abi::seccomp as abi;

#[derive(Clone, Copy)]
pub(super) struct Wait {
    pub(super) caller: u32,
    pub(super) process: u32,
    pub(super) file: OpenFile,
    handle: u32,
}

fn service(operation: u32, handle: u32, a: u32, b: u32) -> Result<Message, u32> {
    #[cfg(target_arch = "dcpu32")]
    {
        let reply = crate::transport::invoke(abi::CALL, operation, [handle, a, b, 0]);
        if reply.status == 0 {
            Ok(reply.words)
        } else {
            Err(reply.words[0])
        }
    }
    #[cfg(not(target_arch = "dcpu32"))]
    {
        let _ = (operation, handle, a, b);
        Err(ENOSYS)
    }
}

pub(super) fn ready(handle: u32) -> i16 {
    service(abi::LISTENER_READY, handle, 0, 0).map_or(0, |w| w[0] as i16)
}
pub(super) fn closed(handle: u32) {
    let _ = service(abi::LISTENER_CLOSE, handle, 0, 0);
}

impl<D: BlockDevice> Server<'_, D> {
    pub(in crate::server) fn seccomp_request(
        &mut self,
        slot: usize,
        caller: u32,
        request: Message,
    ) -> Result<Option<u32>, u32> {
        let op = request[0] & 0xffff;
        if op == SECCOMP_LISTEN {
            let flags = request[1] ^ abi::FILTER_FLAG_NEW_LISTENER;
            if flags & !abi::FILTER_FLAG_LOG != 0 {
                return Err(EINVAL);
            }
            let index = self
                .linux
                .objects
                .iter()
                .position(Option::is_none)
                .ok_or(EMFILE)?;
            let handle = index as u32 + 1;
            let fd = self.anonymous(slot, O_CLOEXEC, Kind::Listener(handle))?;
            if let Err(e) = service(abi::LISTENER_INSTALL, handle, request[2], flags) {
                self.processes[slot]
                    .descriptors
                    .close(fd, &mut self.files)?;
                self.linux.objects[index] = None;
                self.linux.count -= 1;
                return Err(e);
            }
            return Ok(Some(fd));
        }
        let fd = if op == SECCOMP_RECV {
            request[0] >> 16
        } else {
            request[1]
        };
        let file = self.processes[slot].descriptors.get(fd)?;
        let Some(Kind::Listener(handle)) = self
            .files
            .linux_id(file)
            .and_then(|i| self.linux.objects[i])
            .map(|o| o.kind)
        else {
            return Err(crate::ENOTTY);
        };
        match op {
            SECCOMP_RECV => {
                let mut initial = [0; abi::NOTIF_BYTES];
                (self.copy_input)(caller, &mut initial)?;
                if initial.iter().any(|&v| v != 0) {
                    return Err(EINVAL);
                }
                let wait = Wait {
                    caller,
                    process: self.processes[slot].pid,
                    file,
                    handle,
                };
                match self.receive_notification(wait) {
                    Err(EAGAIN) if !self.files.is_nonblocking(file) => {
                        let index = task_slot(caller).ok_or(EINVAL)?;
                        self.files.retain(file);
                        self.linux.notify_waits[index] = Some(wait);
                        return Ok(None);
                    }
                    result => result?,
                }
            }
            SECCOMP_ADDFD => return self.add_notification_fd(slot, caller, handle).map(Some),
            SECCOMP_RESPOND => {
                let mut data = [0; abi::RESPONSE_BYTES];
                (self.copy_input)(caller, &mut data)?;
                service(abi::LISTENER_RESPOND, handle, data.as_ptr() as u32, 0)?;
            }
            SECCOMP_ID_VALID => {
                let mut data = [0; 8];
                (self.copy_input)(caller, &mut data)?;
                service(
                    abi::LISTENER_VALIDATE,
                    handle,
                    u32::from_le_bytes(data[..4].try_into().unwrap()),
                    u32::from_le_bytes(data[4..].try_into().unwrap()),
                )?;
            }
            _ => return Err(crate::ENOTTY),
        }
        Ok(Some(0))
    }

    fn add_notification_fd(&mut self, slot: usize, caller: u32, handle: u32) -> Result<u32, u32> {
        let mut data = [0; 24];
        (self.copy_input)(caller, &mut data)?;
        let word = |n: usize| u32::from_le_bytes(data[n..n + 4].try_into().unwrap());
        let [lo, hi, flags, src, newfd, newflags] =
            [word(0), word(4), word(8), word(12), word(16), word(20)];
        if flags & !(abi::ADDFD_SETFD | abi::ADDFD_SEND) != 0
            || newflags & !O_CLOEXEC != 0
            || flags & abi::ADDFD_SETFD == 0 && newfd != 0
        {
            return Err(EINVAL);
        }
        let file = self.processes[slot].descriptors.get(src)?;
        let [tid, process, ..] = service(abi::LISTENER_VALIDATE, handle, lo, hi)?;
        let table = self.fd_groups.storage(tid, process);
        let desc = &mut self.processes[table].descriptors;
        let fd = if flags & abi::ADDFD_SETFD != 0 {
            if newfd >= desc.open_limit().rlim_cur {
                return Err(EMFILE);
            }
            newfd
        } else {
            desc.free_slot_from(0)? as u32
        };
        // The broker serializes all descriptor changes. Validate immediately
        // before installing the prechecked slot. An atomic SEND can return to
        // the target now: its first fd operation must wait for this dispatch.
        if flags & abi::ADDFD_SEND != 0 {
            let response = [lo, hi, fd, 0, 0, 0];
            service(abi::LISTENER_RESPOND, handle, response.as_ptr() as u32, 0)?;
        } else {
            service(abi::LISTENER_VALIDATE, handle, lo, hi)?;
        }
        let fdflags = if newflags != 0 {
            crate::FD_CLOEXEC as u8
        } else {
            0
        };
        desc.replace(file, fd, fdflags, &mut self.files)
    }

    fn receive_notification(&self, wait: Wait) -> Result<(), u32> {
        let mut record = [0; abi::NOTIF_BYTES];
        service(
            abi::LISTENER_RECV,
            wait.handle,
            record.as_mut_ptr() as u32,
            wait.caller,
        )?;
        if let Err(e) = (self.copy_caller)(wait.caller, &record) {
            let _ = service(
                abi::LISTENER_REQUEUE,
                wait.handle,
                u32::from_le_bytes(record[..4].try_into().unwrap()),
                u32::from_le_bytes(record[4..8].try_into().unwrap()),
            );
            return Err(e);
        }
        Ok(())
    }

    pub(super) fn next_notify_reply(&mut self) -> Option<(u32, Message)> {
        for i in 0..MAX_TASKS {
            let Some(wait) = self.linux.notify_waits[i] else {
                continue;
            };
            let error = match self.receive_notification(wait) {
                Err(EAGAIN) => continue,
                Err(e) => e,
                Ok(()) => 0,
            };
            self.cancel_linux(wait.caller);
            return Some((wait.caller, [error, 0, 0, 0]));
        }
        None
    }
}
