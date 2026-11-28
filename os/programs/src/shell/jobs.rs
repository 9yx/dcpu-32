//! State of the direct children that make up an interactive pipeline.
use super::{syntax::MAX_STAGES, MAX_LINE};
use dcpu32_user::termios::Termios;

pub(super) const MAX_JOBS: usize = 8;

#[derive(Clone, Copy)]
enum Stage {
    Running,
    Stopped(u8),
    Done(u8),
}

pub(super) struct Job {
    pub group: i32,
    pub id: usize,
    pub modes: Option<Termios>,
    pub notice: bool,
    pids: [i32; MAX_STAGES],
    stages: [Stage; MAX_STAGES],
    len: usize,
    command: [u8; MAX_LINE],
    command_len: usize,
    order: u64,
}

impl Job {
    pub(super) fn new(group: i32, pids: &[i32], command: &[u8]) -> Self {
        let mut job = Self {
            group, id: 0, modes: None, notice: false, pids: [0; MAX_STAGES],
            stages: [Stage::Running; MAX_STAGES], len: pids.len(),
            command: [0; MAX_LINE], command_len: command.len(), order: 0,
        };
        job.pids[..pids.len()].copy_from_slice(pids);
        job.command[..command.len()].copy_from_slice(command);
        job
    }

    pub(super) fn command(&self) -> &[u8] {
        &self.command[..self.command_len]
    }

    pub(super) fn record(&mut self, pid: i32, status: i32) -> bool {
        let Some(stage) = self.pids[..self.len].iter().position(|&member| member == pid) else {
            return false;
        };
        self.stages[stage] = match status {
            0xffff => Stage::Running,
            code if code & 0xff == 0x7f => Stage::Stopped((code >> 8) as u8),
            code => Stage::Done(exit_status(code)),
        };
        true
    }

    pub(super) fn last_pid(&self) -> i32 {
        self.pids[self.len - 1]
    }

    pub(super) fn running(&self) -> bool {
        self.stages[..self.len].iter().any(|stage| matches!(stage, Stage::Running))
    }

    pub(super) fn stop_signal(&self) -> Option<u8> {
        self.stages[..self.len].iter().rev().find_map(|stage| match stage {
            &Stage::Stopped(signal) => Some(signal),
            _ => None,
        })
    }

    pub(super) fn resumed(&mut self, mut was_signaled: impl FnMut(i32) -> bool) {
        for (&pid, stage) in self.pids[..self.len].iter().zip(&mut self.stages) {
            if matches!(stage, Stage::Stopped(_)) && was_signaled(pid) {
                *stage = Stage::Running;
            }
        }
    }

    pub(super) fn status(&self) -> Option<u8> {
        match self.stages[self.len - 1] {
            Stage::Done(code) if !self.running() && self.stop_signal().is_none() => Some(code),
            _ => None,
        }
    }
}

pub(super) fn exit_status(status: i32) -> u8 {
    if status & 127 == 0 {
        (status >> 8) as u8
    } else {
        128 + (status & 127) as u8
    }
}

pub(super) struct Jobs {
    slots: [Option<Job>; MAX_JOBS],
    order: u64,
}

impl Jobs {
    pub(super) const fn new() -> Self {
        Self { slots: [const { None }; MAX_JOBS], order: 0 }
    }

    pub(super) fn entries(&self) -> impl Iterator<Item = &Job> {
        self.slots.iter().flatten()
    }

    pub(super) fn take(&mut self, id: usize) -> Option<Job> {
        self.slots.get_mut(id.checked_sub(1)?)?.take()
    }

    pub(super) fn retain(&mut self, mut job: Job) -> usize {
        if job.id == 0 {
            // The kernel has eight task slots including the shell and service.
            // A finished job can still occupy a slot if a notice failed.
            job.id = 1 + self.slots.iter().position(Option::is_none)
                .or_else(|| self.slots.iter().position(|slot| {
                    slot.as_ref().is_some_and(|job| job.status().is_some())
                })).unwrap();
        }
        self.order += 1;
        job.order = self.order;
        let id = job.id;
        self.restore(job);
        id
    }

    pub(super) fn restore(&mut self, job: Job) {
        let id = job.id;
        self.slots[id - 1] = Some(job);
    }

    pub(super) fn record(&mut self, pid: i32, status: i32) {
        for slot in &mut self.slots {
            if let Some(job) = slot {
                let was_running = job.running();
                if job.record(pid, status) {
                    let running = job.running();
                    if was_running != running || job.status().is_some() {
                        job.notice = true;
                        if !running && job.stop_signal().is_some() {
                            self.order += 1;
                            job.order = self.order;
                        }
                    }
                    break;
                }
            }
        }
    }

    pub(super) fn reported(&mut self, id: usize) {
        let slot = &mut self.slots[id - 1];
        if let Some(job) = slot {
            if job.status().is_some() {
                *slot = None;
            } else {
                job.notice = false;
            }
        }
    }

    pub(super) fn get(&self, id: usize) -> Option<&Job> {
        self.slots.get(id.checked_sub(1)?)?.as_ref()
    }

    pub(super) fn preferred(&self, except: Option<usize>) -> Option<usize> {
        self.entries().filter(|job| Some(job.id) != except && job.status().is_none())
            .max_by_key(|job| (!job.running(), job.order))
            .map(|job| job.id)
    }

    pub(super) fn select(&self, operand: &[u8]) -> Option<usize> {
        let current = self.preferred(None);
        let name = operand.strip_prefix(b"%")?;
        match name {
            b"%" | b"+" => current,
            b"-" => self.preferred(current),
            b"" | b"?" => None,
            _ if name.iter().all(u8::is_ascii_digit) => {
                let id = core::str::from_utf8(name).ok()?.parse().ok()?;
                self.get(id).map(|job| job.id)
            }
            _ => {
                let mut matches = self.entries().filter(|job| {
                    if let Some(text) = name.strip_prefix(b"?") {
                        job.command().windows(text.len()).any(|part| part == text)
                    } else {
                        job.command().starts_with(name)
                    }
                });
                let job = matches.next()?;
                matches.next().is_none().then_some(job.id)
            }
        }
    }
}
