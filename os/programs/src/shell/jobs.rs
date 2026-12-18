//! Pipeline state and bounded retention of asynchronous exit statuses.
use dcpu32_user::process::MAX_TASKS;
extern crate alloc;
use alloc::vec::Vec;
use dcpu32_user::termios::Termios;

pub(super) const MAX_JOBS: usize = MAX_TASKS;
// Keep the POSIX minimum CHILD_MAX worth of completed process IDs.
const SAVED_STATUSES: usize = 25;

#[derive(Clone, Copy)]
enum Stage {
    Running,
    Stopped(u8),
    Done(u8, u8),
}

#[derive(Clone, Copy, Default)]
pub(super) struct PipelineStatus {
    pub(super) pipefail: bool,
    pub(super) negated: bool,
}

impl PipelineStatus {
    pub(super) fn next_stage(self, previous: u8, status: u8) -> u8 {
        if self.pipefail && status == 0 { previous } else { status }
    }

    pub(super) fn report(self, status: u8) -> u8 {
        if self.negated { u8::from(status == 0) } else { status }
    }
}

pub(super) struct Job {
    pub group: Option<i32>,
    pub id: usize,
    pub modes: Option<Termios>,
    pub notice: bool,
    known: bool,
    pids: [i32; MAX_TASKS],
    stages: [Stage; MAX_TASKS],
    len: usize,
    pipeline_status: PipelineStatus,
    command: Vec<u8>,
    order: u64,
    known_since: u64,
}

impl Job {
    pub(super) fn new(group: Option<i32>, pids: &[i32], command: Vec<u8>, pipeline_status: PipelineStatus) -> Self {
        let mut job = Self {
            group, id: 0, modes: None, notice: false, known: true, pids: [0; MAX_TASKS],
            stages: [Stage::Running; MAX_TASKS], len: pids.len(),
            pipeline_status,
            command, order: 0, known_since: 0,
        };
        job.pids[..pids.len()].copy_from_slice(pids);
        job
    }

    pub(super) fn command(&self) -> &[u8] {
        &self.command
    }

    pub(super) fn record(&mut self, pid: i32, status: i32) -> bool {
        let Some(stage) = self.pids[..self.len].iter().position(|&member| member == pid) else {
            return false;
        };
        self.stages[stage] = match status {
            0xffff => Stage::Running,
            code if code & 0xff == 0x7f => Stage::Stopped((code >> 8) as u8),
            code => Stage::Done(exit_status(code), (code & 0x7f) as u8),
        };
        true
    }

    pub(super) fn last_pid(&self) -> i32 {
        self.pids[self.len - 1]
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(super) fn terminated_by(&self, signal: u8) -> bool {
        matches!(self.stages[self.len - 1], Stage::Done(_, observed) if observed == signal)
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

    fn last_status(&self) -> Option<u8> {
        match self.stages[self.len - 1] {
            Stage::Done(code, _) => Some(code),
            _ => None,
        }
    }

    fn listed(&self) -> bool {
        self.known && self.group.is_some()
    }

    pub(super) fn status(&self) -> Option<u8> {
        self.completion().map(|(status, _)| status)
    }

    pub(super) fn completion(&self) -> Option<(u8, u8)> {
        let Stage::Done(last, signal) = self.stages[self.len - 1] else { return None };
        if self.running() || self.stop_signal().is_some() {
            return None;
        }
        let policy = self.pipeline_status;
        let (status, signal) = if policy.pipefail && last == 0 {
            self.stages[..self.len].iter().rev().find_map(|stage| match *stage {
                Stage::Done(status, signal) if status != 0 => Some((status, signal)),
                _ => None,
            }).unwrap_or((last, signal))
        } else {
            (last, signal)
        };
        Some((policy.report(status), signal))
    }

    fn process_status(&self) -> Option<u8> {
        // The PID associated with a background pipeline represents its
        // result. With pipefail, a preceding stage can still change it.
        let policy = self.pipeline_status;
        if policy.pipefail {
            self.status()
        } else {
            self.last_status().map(|status| policy.report(status))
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

#[derive(Clone, Copy)]
struct Completion {
    pid: i32,
    code: u8,
    order: u64,
}

#[derive(Clone, Copy)]
pub(super) enum WaitTarget {
    Process(i32),
    Job(usize),
}

#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(super) enum WaitStatus {
    // A whole pipeline may need events from any direct child.
    Pending(Option<i32>),
    Complete(u8),
    Unknown,
}

// A zero discriminant lets the empty static table stay in BSS.
#[repr(u8)]
enum JobSlot {
    Empty,
    Active(Job),
}

impl JobSlot {
    fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    fn as_ref(&self) -> Option<&Job> {
        match self {
            Self::Active(job) => Some(job),
            Self::Empty => None,
        }
    }

    fn as_mut(&mut self) -> Option<&mut Job> {
        match self {
            Self::Active(job) => Some(job),
            Self::Empty => None,
        }
    }

    fn take(&mut self) -> Option<Job> {
        match core::mem::replace(self, Self::Empty) {
            Self::Active(job) => Some(job),
            Self::Empty => None,
        }
    }
}

pub(super) struct Jobs {
    slots: [JobSlot; MAX_JOBS],
    saved: [Option<Completion>; SAVED_STATUSES],
    order: u64,
}

impl Jobs {
    pub(super) const fn new() -> Self {
        Self { slots: [const { JobSlot::Empty }; MAX_JOBS], saved: [None; SAVED_STATUSES], order: 0 }
    }

    pub(super) fn clear(&mut self) {
        self.slots.fill_with(|| JobSlot::Empty);
        self.saved.fill(None);
        self.order = 0;
    }

    pub(super) fn entries(&self) -> impl Iterator<Item = &Job> {
        self.slots.iter().filter_map(JobSlot::as_ref).filter(|job| job.listed())
    }

    pub(super) fn has_tracked_children(&self) -> bool {
        self.slots.iter().filter_map(JobSlot::as_ref).any(|job| job.status().is_none())
    }

    pub(super) fn has_unfinished_known_jobs(&self) -> bool {
        self.slots.iter().filter_map(JobSlot::as_ref).any(|job| job.known && job.status().is_none())
    }

    pub(super) fn take(&mut self, id: usize) -> Option<Job> {
        self.slots.get_mut(id.checked_sub(1)?)?.take()
    }

    pub(super) fn retain(&mut self, mut job: Job) -> usize {
        if job.id == 0 {
            // An unfinished job occupies at least one kernel task slot.
            // Reclaim a finished entry when a notice could not be written.
            job.id = 1 + self.slots.iter().position(JobSlot::is_empty)
                .or_else(|| self.slots.iter().position(|slot| {
                    slot.as_ref().is_some_and(|job| job.status().is_some())
                })).unwrap();
        }
        self.order += 1;
        job.order = self.order;
        job.known_since = self.order;
        let id = job.id;
        if !self.slots[id - 1].is_empty() {
            self.reported(id);
        }
        self.restore(job);
        id
    }

    pub(super) fn restore(&mut self, job: Job) {
        let id = job.id;
        self.slots[id - 1] = JobSlot::Active(job);
    }

    pub(super) fn restore_background(&mut self, mut job: Job) {
        // Make it current without registering the same PID a second time.
        self.order += 1;
        job.order = self.order;
        self.restore(job);
    }

    pub(super) fn record(&mut self, pid: i32, status: i32) {
        for (index, slot) in self.slots.iter_mut().enumerate() {
            let Some(job) = slot.as_mut() else { continue; };
            let was_running = job.running();
            if !job.record(pid, status) {
                continue;
            }
            let running = job.running();
            if !job.listed() && job.status().is_some() {
                self.reported(index + 1);
            } else if job.listed() && (was_running != running || job.status().is_some()) {
                job.notice = true;
                if !running && job.stop_signal().is_some() {
                    self.order += 1;
                    job.order = self.order;
                }
            }
            return;
        }
    }

    pub(super) fn reported(&mut self, id: usize) {
        let slot = &mut self.slots[id - 1];
        if let Some(job) = slot.as_mut() {
            if let Some(code) = job.status() {
                let completion = job.known.then(|| Completion {
                    pid: job.last_pid(), code, order: job.known_since,
                });
                *slot = JobSlot::Empty;
                if let Some(completion) = completion {
                    self.save(completion);
                }
            } else {
                job.notice = false;
            }
        }
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(super) fn notice_delivered(&mut self, id: usize) {
        if let Some(job) = self.slots[id - 1].as_mut() {
            job.notice = false;
        }
    }

    fn save(&mut self, completion: Completion) {
        // A late exit from an older job cannot displace a newer PID.
        let slot = self.saved.iter_mut()
            .min_by_key(|entry| entry.map(|saved| saved.order)).unwrap();
        if slot.is_none_or(|saved| saved.order < completion.order) {
            *slot = Some(completion);
        }
    }

    pub(super) fn collect(&mut self, target: WaitTarget) -> WaitStatus {
        if let WaitTarget::Process(pid) = target {
            if let Some(entry) = self.saved.iter_mut().find(|entry| entry.is_some_and(|saved| saved.pid == pid)) {
                return WaitStatus::Complete(entry.take().unwrap().code);
            }
        }
        let slot = match target {
            WaitTarget::Process(pid) => self.slots.iter_mut().find(|slot| {
                slot.as_ref().is_some_and(|job| job.known && job.last_pid() == pid)
            }),
            WaitTarget::Job(id) => id.checked_sub(1).and_then(|index| self.slots.get_mut(index))
                .filter(|slot| slot.as_ref().is_some_and(Job::listed)),
        };
        let Some(slot) = slot else { return WaitStatus::Unknown; };
        let job = slot.as_mut().unwrap();
        let (code, pid) = match target {
            WaitTarget::Process(pid) => (job.process_status(), (!job.pipeline_status.pipefail).then_some(pid)),
            WaitTarget::Job(_) => (job.status(), None),
        };
        let Some(code) = code else { return WaitStatus::Pending(pid); };
        if job.status().is_some() {
            *slot = JobSlot::Empty;
        } else {
            // The associated PID was consumed. Keep reaping the remaining
            // stages without exposing their old job number to the shell.
            job.known = false;
        }
        WaitStatus::Complete(code)
    }

    pub(super) fn discard_known_completions(&mut self) {
        self.saved.fill(None);
        for slot in &mut self.slots {
            if slot.as_ref().is_some_and(|job| job.status().is_some()) {
                *slot = JobSlot::Empty;
            }
        }
    }

    pub(super) fn get(&self, id: usize) -> Option<&Job> {
        self.slots.get(id.checked_sub(1)?)?.as_ref().filter(|job| job.listed())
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

#[cfg(test)]
mod tests {
    use super::{Job, Jobs, PipelineStatus, WaitStatus, WaitTarget};

    #[test]
    fn consuming_last_pid_hides_the_job_but_keeps_its_other_stage_tracked() {
        let mut jobs = Jobs::new();
        let id = jobs.retain(Job::new(Some(3), &[4, 3], b"cat | exit 37".to_vec(), PipelineStatus::default()));
        assert_eq!(jobs.collect(WaitTarget::Process(3)), WaitStatus::Pending(Some(3)));
        jobs.record(3, 37 << 8);
        assert_eq!(jobs.collect(WaitTarget::Job(id)), WaitStatus::Pending(None));
        assert_eq!(jobs.collect(WaitTarget::Process(3)), WaitStatus::Complete(37));
        assert!(jobs.get(id).is_none());
        assert!(jobs.has_tracked_children());
        jobs.record(4, 0);
        assert!(!jobs.has_tracked_children());
        assert_eq!(jobs.collect(WaitTarget::Process(3)), WaitStatus::Unknown);
    }

    #[test]
    fn job_wait_consumes_the_last_stage_status_only_after_all_stages_exit() {
        let mut jobs = Jobs::new();
        let id = jobs.retain(Job::new(Some(3), &[4, 3], b"cat | exit 37".to_vec(), PipelineStatus::default()));
        jobs.record(3, 37 << 8);
        jobs.record(4, (19 << 8) | 0x7f);
        assert_eq!(jobs.collect(WaitTarget::Job(id)), WaitStatus::Pending(None));
        jobs.record(4, 0);
        assert_eq!(jobs.collect(WaitTarget::Job(id)), WaitStatus::Complete(37));
        assert_eq!(jobs.collect(WaitTarget::Process(3)), WaitStatus::Unknown);
    }

    #[test]
    fn pipefail_waits_for_preceding_stages_and_uses_pipeline_order() {
        let mut jobs = Jobs::new();
        let policy = PipelineStatus { pipefail: true, negated: false };
        let id = jobs.retain(Job::new(Some(3), &[5, 4, 3], b"a | b | c".to_vec(), policy));
        jobs.record(3, 0);
        jobs.record(4, 37 << 8);
        assert_eq!(jobs.collect(WaitTarget::Process(3)), WaitStatus::Pending(None));
        jobs.record(5, 42 << 8);
        assert_eq!(jobs.collect(WaitTarget::Job(id)), WaitStatus::Complete(37));
    }

    #[test]
    fn reported_pipeline_saves_its_negated_status_for_wait() {
        let mut jobs = Jobs::new();
        let policy = PipelineStatus { pipefail: true, negated: true };
        jobs.retain(Job::new(None, &[4, 3], b"! a | b".to_vec(), policy));
        jobs.record(3, 0);
        jobs.record(4, 37 << 8);
        assert_eq!(jobs.collect(WaitTarget::Process(3)), WaitStatus::Complete(0));
    }

    #[test]
    fn retention_is_by_launch_order_even_if_the_oldest_process_finishes_last() {
        let mut jobs = Jobs::new();
        jobs.retain(Job::new(None, &[3], b"old".to_vec(), PipelineStatus::default()));
        for pid in 100..125 {
            jobs.retain(Job::new(None, &[pid], b"child".to_vec(), PipelineStatus::default()));
            jobs.record(pid, 37 << 8);
        }
        jobs.record(3, 0);
        assert_eq!(jobs.collect(WaitTarget::Process(3)), WaitStatus::Unknown);
        jobs.retain(Job::new(None, &[125], b"newest".to_vec(), PipelineStatus::default()));
        jobs.record(125, 42 << 8);
        assert_eq!(jobs.collect(WaitTarget::Process(100)), WaitStatus::Unknown);
        assert_eq!(jobs.collect(WaitTarget::Process(101)), WaitStatus::Complete(37));
        assert_eq!(jobs.collect(WaitTarget::Process(125)), WaitStatus::Complete(42));
    }

    #[test]
    fn background_resume_does_not_make_an_old_pid_new_again() {
        let mut jobs = Jobs::new();
        let old = jobs.retain(Job::new(Some(3), &[3], b"old".to_vec(), PipelineStatus::default()));
        jobs.record(3, (19 << 8) | 0x7f);
        for pid in 100..125 {
            jobs.retain(Job::new(None, &[pid], b"child".to_vec(), PipelineStatus::default()));
            jobs.record(pid, 37 << 8);
        }
        let mut job = jobs.take(old).unwrap();
        job.resumed(|_| true);
        jobs.restore_background(job);
        jobs.record(3, 0);
        jobs.reported(old);
        assert_eq!(jobs.collect(WaitTarget::Process(3)), WaitStatus::Unknown);
        assert_eq!(jobs.collect(WaitTarget::Process(100)), WaitStatus::Complete(37));
    }
}
