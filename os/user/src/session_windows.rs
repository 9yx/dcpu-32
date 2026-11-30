use crate::{ENOENT, ENOSPC, EOVERFLOW, EPERM};

pub(crate) const MAX_WINDOWS: usize = 128;

#[derive(Clone, Copy)]
struct Window {
    id: u32,
    process: u32,
    published: bool,
}

pub(crate) struct SessionWindows {
    windows: [Option<Window>; MAX_WINDOWS],
    next: u32,
}

impl SessionWindows {
    pub(crate) const fn new() -> Self {
        Self { windows: [None; MAX_WINDOWS], next: 1 }
    }

    pub(crate) fn reserve(&mut self, process: u32) -> Result<u32, u32> {
        if process == 0 {
            return Err(EPERM);
        }
        let slot = self.windows.iter_mut().find(|slot| slot.is_none()).ok_or(ENOSPC)?;
        let id = self.next;
        self.next = id.checked_add(1).ok_or(EOVERFLOW)?;
        *slot = Some(Window { id, process, published: false });
        Ok(id)
    }

    pub(crate) fn publish(&mut self, id: u32) -> Result<(), u32> {
        let window = self.windows.iter_mut().flatten().find(|window| window.id == id).ok_or(ENOENT)?;
        window.published = true;
        Ok(())
    }

    pub(crate) fn owns(&self, process: u32, id: u32) -> bool {
        self.windows.iter().flatten().any(|window| {
            window.id == id && window.process == process && window.published
        })
    }

    pub(crate) fn first_published(&self, process: u32) -> Option<u32> {
        self.windows.iter().flatten().find(|window| window.process == process && window.published)
            .map(|window| window.id)
    }

    pub(crate) fn cancel_reservation(&mut self, id: u32) {
        if let Some(slot) = self.windows.iter_mut().find(|slot| {
            slot.is_some_and(|window| window.id == id && !window.published)
        }) {
            *slot = None;
        }
    }

    pub(crate) fn remove(&mut self, process: u32, id: u32) -> Result<bool, u32> {
        let Some(slot) = self.windows.iter_mut().find(|slot| slot.is_some_and(|window| window.id == id)) else {
            return Ok(false);
        };
        if !slot.is_some_and(|window| window.process == process && window.published) {
            return Err(EPERM);
        }
        *slot = None;
        Ok(true)
    }

    pub(crate) fn reset_process(&mut self, process: u32) {
        for slot in &mut self.windows {
            if slot.is_some_and(|window| window.process == process) {
                *slot = None;
            }
        }
    }
}
