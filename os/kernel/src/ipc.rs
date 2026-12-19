//! Synchronous call queue. The scheduler owns task states and chooses which
//! callers may run. Only this module changes queue order and reply ownership.

pub(crate) struct Calls<const N: usize> {
    queue: [usize; N],
    len: usize,
    // A server can be waiting on a backend while holding its client's reply.
    owners: [Option<usize>; N],
}

impl<const N: usize> Calls<N> {
    pub(crate) const EMPTY: Self = Self {
        queue: [0; N],
        len: 0,
        owners: [None; N],
    };

    pub(crate) fn pending(&self) -> &[usize] {
        &self.queue[..self.len]
    }

    pub(crate) fn enqueue(&mut self, caller: usize) {
        debug_assert!(caller < N && !self.pending().contains(&caller));
        self.queue[self.len] = caller;
        self.len += 1;
    }

    pub(crate) fn remove(&mut self, index: usize) -> usize {
        let caller = self.pending()[index];
        self.queue.copy_within(index + 1..self.len, index);
        self.len -= 1;
        caller
    }

    pub(crate) fn receive(&mut self, preferred: Option<usize>, accepts: impl Fn(usize) -> bool) -> Option<usize> {
        let pending = self.pending();
        let index = preferred.and_then(|slot| pending.iter().position(|&id| id == slot))
            .or_else(|| pending.iter().position(|&id| accepts(id)))?;
        Some(self.remove(index))
    }

    pub(crate) fn owner(&self, server: usize) -> Option<usize> {
        self.owners[server]
    }

    pub(crate) fn bind(&mut self, server: usize, caller: usize) {
        debug_assert!(self.owner(server).is_none() || self.owner(server) == Some(caller));
        self.owners[server] = Some(caller);
    }

    pub(crate) fn release(&mut self, server: usize) -> Option<usize> {
        self.owners[server].take()
    }

    pub(crate) fn disconnect(&mut self, dead: usize) -> Option<usize> {
        let caller = self.release(dead);
        for owner in &mut self.owners {
            if *owner == Some(dead) {
                *owner = None;
            }
        }
        caller
    }
}

#[test]
fn preferred_receive_preserves_other_callers_and_fifo_fallback() {
    let mut calls = Calls::<4>::EMPTY;
    for caller in [2, 0, 3] { calls.enqueue(caller); }
    assert_eq!(calls.receive(Some(0), |_| true), Some(0));
    assert_eq!(calls.receive(None, |_| false), None);
    assert_eq!(calls.pending(), &[2, 3]);
    assert_eq!(calls.receive(Some(1), |_| true), Some(2));
    assert_eq!(calls.receive(None, |_| true), Some(3));
    assert_eq!(calls.receive(None, |_| true), None);
}

#[test]
fn disconnect_breaks_both_links_of_a_nested_call() {
    let mut calls = Calls::<6>::EMPTY;
    calls.bind(1, 0);
    calls.bind(2, 1);
    calls.bind(4, 3);
    assert_eq!(calls.disconnect(1), Some(0));
    assert_eq!(calls.owner(2), None);
    assert_eq!(calls.disconnect(1), None);
    assert_eq!(calls.owner(4), Some(3));
}
