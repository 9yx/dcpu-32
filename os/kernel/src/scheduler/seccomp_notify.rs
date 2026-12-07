//! Seccomp notification lifetime and atomic dispatch of a supervisor-approved trap.
use super::{task_slot, BufferOperation, Kernel, State, EX, SERVER};
use dcpu32_os_abi::seccomp::*;

impl Kernel {
    pub(super) fn wait_for_listener(&mut self, listener: Option<u32>) {
        let Some(listener) = listener else {
            return self.tasks[self.current].error(38);
        };
        self.notif_sequence = self.notif_sequence.wrapping_add(1).max(1);
        self.tasks[self.current].state = State::SeccompWait {
            listener,
            id: self.notif_sequence,
            received: false,
        };
        self.notif_wakeup = true;
        self.wake_posix_receiver();
    }

    fn received_notification(&self, listener: u32, id: u64) -> Result<usize, u32> {
        self.tasks[..self.slot_end]
            .iter()
            .position(|t| {
                t.state
                    == State::SeccompWait {
                        listener,
                        id,
                        received: true,
                    }
            })
            .ok_or(2)
    }

    pub(super) fn listener_call(
        &mut self,
        caller: usize,
        op: u32,
        args: [u32; 4],
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        if caller != SERVER {
            return self.tasks[caller].error(1);
        }
        let [listener, a, b, _] = args;
        let result = self.listener_operation(op, listener, a, b, transfer);
        match result {
            Ok(words) => self.tasks[caller].frame.complete(0, 0, words),
            Err(error) => self.tasks[caller].error(error),
        }
    }

    fn listener_operation(
        &mut self,
        op: u32,
        listener: u32,
        a: u32,
        b: u32,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) -> Result<[u32; 4], u32> {
        if op == LISTENER_INSTALL {
            let client = self.reply_owner[SERVER]
                .filter(|&s| self.tasks[s].state == State::AwaitingReply)
                .ok_or(1u32)?;
            if self.listener_program(listener).is_some() {
                return Err(16);
            }
            self.install_filter_with_listener(client, b, a, transfer, Some(listener))?;
            return Ok([0; 4]);
        }
        if self.listener_program(listener).is_none() {
            return Err(2);
        }
        let notified = |state| matches!(state, State::SeccompWait { listener: h, received: false, .. } if h == listener);
        let id = u64::from(a) | (u64::from(b) << 32);
        match op {
            LISTENER_CLOSE => {
                self.close_listener(listener);
                for task in &mut self.tasks[..self.slot_end] {
                    if matches!(task.state, State::SeccompWait { listener: h, .. } if h == listener)
                    {
                        task.error(38);
                    }
                }
            }
            LISTENER_READY => {
                let mut events = if self.listener_has_tasks(listener) {
                    0
                } else {
                    16
                };
                for task in &self.tasks[..self.slot_end] {
                    if let State::SeccompWait {
                        listener: h,
                        received,
                        ..
                    } = task.state
                    {
                        if h == listener {
                            events |= if received { 4 } else { 1 };
                        }
                    }
                }
                return Ok([events, 0, 0, 0]);
            }
            LISTENER_RECV => {
                let viewer = task_slot(b)
                    .filter(|&s| self.tasks[s].pid == b)
                    .ok_or(3u32)?;
                let slot = self.tasks[..self.slot_end]
                    .iter()
                    .position(|t| notified(t.state))
                    .ok_or(11u32)?;
                let State::SeccompWait { id, .. } = self.tasks[slot].state else {
                    unreachable!()
                };
                let frame = self.tasks[slot].frame;
                let mut packet = [0; NOTIF_BYTES];
                packet[..8].copy_from_slice(&id.to_le_bytes());
                packet[8..12].copy_from_slice(&self.visible_tid(viewer, slot).to_le_bytes());
                packet[16..20].copy_from_slice(&frame.regs[EX].to_le_bytes());
                packet[20..24].copy_from_slice(&AUDIT_ARCH_DCPU32.to_le_bytes());
                packet[24..32].copy_from_slice(&u64::from(frame.pc).to_le_bytes());
                for (field, reg) in packet[32..].chunks_exact_mut(8).zip(&frame.regs[..6]) {
                    field.copy_from_slice(&u64::from(*reg).to_le_bytes());
                }
                transfer(BufferOperation::WriteUser {
                    root: self.tasks[SERVER].frame.root,
                    address: a,
                    bytes: &packet,
                })?;
                self.tasks[slot].state = State::SeccompWait {
                    listener,
                    id,
                    received: true,
                };
            }
            LISTENER_REQUEUE => {
                let slot = self.received_notification(listener, id)?;
                self.tasks[slot].state = State::SeccompWait {
                    listener,
                    id,
                    received: false,
                };
                self.notif_wakeup = true;
            }
            LISTENER_VALIDATE => {
                let slot = self.received_notification(listener, id)?;
                return Ok([self.tasks[slot].pid, self.tasks[slot].process_id, 0, 0]);
            }
            LISTENER_RESPOND => {
                let mut response = [0; RESPONSE_BYTES];
                transfer(BufferOperation::ReadUser {
                    root: self.tasks[SERVER].frame.root,
                    address: a,
                    output: &mut response,
                })?;
                let id = u64::from_le_bytes(response[..8].try_into().unwrap());
                let value = u64::from_le_bytes(response[8..16].try_into().unwrap());
                let error = i32::from_le_bytes(response[16..20].try_into().unwrap());
                let flags = u32::from_le_bytes(response[20..].try_into().unwrap());
                if !(-4095..=0).contains(&error)
                    || flags & !NOTIF_CONTINUE != 0
                    || flags != 0 && (value != 0 || error != 0)
                {
                    return Err(22);
                }
                let slot = self.received_notification(listener, id)?;
                if flags == NOTIF_CONTINUE {
                    self.continue_trap = Some(slot);
                    self.tasks[slot].state = State::Ready;
                } else if error != 0 {
                    self.tasks[slot].error((-error) as u32);
                } else {
                    self.tasks[slot].frame.complete(
                        0,
                        0,
                        [value as u32, (value >> 32) as u32, 0, 0],
                    );
                    self.tasks[slot].state = State::Ready;
                }
            }
            _ => return Err(22),
        }
        Ok([0; 4])
    }
}
