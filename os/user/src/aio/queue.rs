//! Request state and FIFO dispatch for one process.
use crate::{EAGAIN, EBUSY, ECANCELED, EINPROGRESS, EINVAL};

const CAPACITY: usize = 8;

#[derive(Debug, PartialEq, Eq)]
pub enum Cancellation {
    Canceled,
    Running,
    Done,
}

enum State<Job> {
    Pending(Job),
    Running,
    Done(Result<usize, u32>),
}

struct Entry<Job> {
    key: usize,
    order: u64,
    state: State<Job>,
}

pub(super) struct Queue<Job> {
    entries: [Option<Entry<Job>>; CAPACITY],
    order: u64,
}

impl<Job> Queue<Job> {
    pub(super) const fn new() -> Self {
        Self { entries: [const { None }; CAPACITY], order: 0 }
    }

    fn index(&self, key: usize) -> Result<usize, u32> {
        self.entries.iter().position(|entry| entry.as_ref().is_some_and(|entry| entry.key == key))
            .ok_or(EINVAL)
    }

    pub(super) fn check_submit(&self, key: usize) -> Result<usize, u32> {
        if key == 0 { return Err(EINVAL); }
        if self.index(key).is_ok() { return Err(EBUSY); }
        self.entries.iter().position(Option::is_none).ok_or(EAGAIN)
    }

    pub(super) fn submit(&mut self, slot: usize, key: usize, job: Job) -> Result<(), u32> {
        let order = self.order.checked_add(1).ok_or(EAGAIN)?;
        self.entries[slot] = Some(Entry { key, order, state: State::Pending(job) });
        self.order = order;
        Ok(())
    }

    pub(super) fn start(&mut self) -> Option<(usize, Job)> {
        let entry = self.entries.iter_mut().flatten()
            .filter(|entry| matches!(entry.state, State::Pending(_)))
            .min_by_key(|entry| entry.order)?;
        let State::Pending(job) = core::mem::replace(&mut entry.state, State::Running) else {
            unreachable!();
        };
        Some((entry.key, job))
    }

    pub(super) fn finish(&mut self, key: usize, result: Result<usize, u32>) {
        let slot = self.index(key).expect("running request remains in the queue");
        let entry = self.entries[slot].as_mut().unwrap();
        assert!(matches!(entry.state, State::Running));
        entry.state = State::Done(result);
    }

    pub(super) fn status(&self, key: usize) -> Result<u32, u32> {
        let entry = self.entries[self.index(key)?].as_ref().unwrap();
        Ok(match entry.state {
            State::Pending(_) | State::Running => EINPROGRESS,
            State::Done(result) => result.err().unwrap_or(0),
        })
    }

    pub(super) fn take(&mut self, key: usize) -> Result<Result<usize, u32>, u32> {
        let slot = self.index(key)?;
        let State::Done(result) = self.entries[slot].as_ref().unwrap().state else {
            return Err(EINPROGRESS);
        };
        self.entries[slot] = None;
        Ok(result)
    }

    pub(super) fn cancel(&mut self, key: usize) -> Result<(Cancellation, Option<Job>), u32> {
        let slot = self.index(key)?;
        let entry = self.entries[slot].as_mut().unwrap();
        Ok(match entry.state {
            State::Running => (Cancellation::Running, None),
            State::Done(_) => (Cancellation::Done, None),
            State::Pending(_) => {
                let State::Pending(job) =
                    core::mem::replace(&mut entry.state, State::Done(Err(ECANCELED)))
                else { unreachable!() };
                (Cancellation::Canceled, Some(job))
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatches_in_submission_order_across_slot_reuse() {
        let mut queue = Queue::new();
        for key in 1..=CAPACITY {
            let slot = queue.check_submit(key).unwrap();
            queue.submit(slot, key, key * 10).unwrap();
        }
        assert_eq!(queue.check_submit(1), Err(EBUSY));
        assert_eq!(queue.check_submit(CAPACITY + 1), Err(EAGAIN));
        assert_eq!(queue.start(), Some((1, 10)));
        assert_eq!(queue.status(1), Ok(EINPROGRESS));
        assert_eq!(queue.take(1), Err(EINPROGRESS));
        queue.finish(1, Ok(10));
        assert_eq!(queue.take(1), Ok(Ok(10)));
        assert_eq!(queue.take(1), Err(EINVAL));
        let slot = queue.check_submit(1).unwrap();
        queue.submit(slot, 1, 99).unwrap();
        assert_eq!(queue.start(), Some((2, 20)));
        assert_eq!(queue.cancel(2), Ok((Cancellation::Running, None)));
        assert_eq!(queue.cancel(3), Ok((Cancellation::Canceled, Some(30))));
        assert_eq!(queue.cancel(3), Ok((Cancellation::Done, None)));
        assert_eq!(queue.status(3), Ok(ECANCELED));
        assert_eq!(queue.take(3), Ok(Err(ECANCELED)));
        for key in 4..=CAPACITY {
            assert_eq!(queue.start(), Some((key, key * 10)));
        }
        assert_eq!(queue.start(), Some((1, 99)));
        assert_eq!(queue.start(), None);
    }
}
