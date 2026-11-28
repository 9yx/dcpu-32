//! Priority queues for ordering output by signed driver-supplied keys.

use crate::Error;

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PriorityQueueHandle(u32);

impl PriorityQueueHandle {
    pub const fn raw(self) -> u32 {
        self.0
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PriorityQueueEntry {
    pub key: i32,
    pub tag: i32,
}

struct Queue<'a> {
    storage: &'a mut [PriorityQueueEntry],
    capacity: u32,
    start: usize,
    len: usize,
    heap: bool,
}

/// Independent handle namespace for the six GDI priority queue operations.
/// Each queue borrows the caller's backing storage until deletion.
pub struct PriorityQueues<'a, const SLOTS: usize = 8> {
    slots: [Option<(PriorityQueueHandle, Queue<'a>)>; SLOTS],
    next: u32,
}

impl<'a, const SLOTS: usize> PriorityQueues<'a, SLOTS> {
    pub const fn new() -> Self {
        Self {
            slots: [const { None }; SLOTS],
            next: 1,
        }
    }

    /// `capacity` is the maximum number of entries before any calls to `size_pq`.
    pub fn create_pq(
        &mut self,
        capacity: u32,
        storage: &'a mut [PriorityQueueEntry],
    ) -> Result<PriorityQueueHandle, Error> {
        check_storage(capacity, storage.len())?;
        let slot = self
            .slots
            .iter_mut()
            .find(|slot| slot.is_none())
            .ok_or(Error::Capacity)?;
        let handle = PriorityQueueHandle(self.next);
        self.next = self.next.checked_add(1).ok_or(Error::Overflow)?;
        *slot = Some((
            handle,
            Queue {
                storage,
                capacity,
                start: 0,
                len: 0,
                heap: false,
            },
        ));
        Ok(handle)
    }

    /// Return the tag for the lowest signed key, preserving the queue.
    pub fn min_pq(&self, handle: PriorityQueueHandle) -> Result<Option<i32>, Error> {
        let queue = &self.slots[self.index(handle)?].as_ref().unwrap().1;
        Ok(queue.minimum())
    }

    /// Return and remove the tag for the lowest signed key.
    pub fn extract_pq(&mut self, handle: PriorityQueueHandle) -> Result<Option<i32>, Error> {
        Ok(self.queue_mut(handle)?.extract())
    }

    /// Insert a tag with a signed sort key. Ascending input retains insertion
    /// order for equal keys until an inversion changes the queue to a binary heap.
    pub fn insert_pq(
        &mut self,
        handle: PriorityQueueHandle,
        tag: i32,
        key: i32,
    ) -> Result<(), Error> {
        self.queue_mut(handle)?
            .insert(PriorityQueueEntry { key, tag })
    }

    /// Query capacity with zero, or add a signed number of available entries.
    /// A resize must fit the backing storage and leave an unused slot.
    pub fn size_pq(&mut self, handle: PriorityQueueHandle, delta: i32) -> Result<u32, Error> {
        let queue = self.queue_mut(handle)?;
        if delta != 0 {
            let capacity = u32::try_from(i64::from(queue.capacity) + i64::from(delta))
                .map_err(|_| Error::Overflow)?;
            check_storage(capacity, queue.storage.len())?;
            // The OEM resize checks the next one-based insertion index.
            if capacity as usize <= queue.len {
                return Err(Error::Capacity);
            }
            queue.capacity = capacity;
        }
        Ok(queue.capacity)
    }

    /// Delete the queue and return its backing storage to the caller.
    pub fn delete_pq(
        &mut self,
        handle: PriorityQueueHandle,
    ) -> Result<&'a mut [PriorityQueueEntry], Error> {
        let index = self.index(handle)?;
        let (_, queue) = self.slots[index].take().unwrap();
        Ok(queue.storage)
    }

    fn index(&self, handle: PriorityQueueHandle) -> Result<usize, Error> {
        self.slots
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|(id, _)| *id == handle))
            .ok_or(Error::InvalidHandle)
    }

    fn queue_mut(&mut self, handle: PriorityQueueHandle) -> Result<&mut Queue<'a>, Error> {
        let index = self.index(handle)?;
        Ok(&mut self.slots[index].as_mut().unwrap().1)
    }
}

impl<const SLOTS: usize> Default for PriorityQueues<'_, SLOTS> {
    fn default() -> Self {
        Self::new()
    }
}

fn check_storage(capacity: u32, storage: usize) -> Result<(), Error> {
    if usize::try_from(capacity).is_ok_and(|capacity| capacity <= storage) {
        Ok(())
    } else {
        Err(Error::Capacity)
    }
}

impl Queue<'_> {
    fn minimum(&self) -> Option<i32> {
        (self.len != 0).then(|| self.storage[self.start].tag)
    }

    fn insert(&mut self, entry: PriorityQueueEntry) -> Result<(), Error> {
        if self.len == self.capacity as usize {
            return Err(Error::Capacity);
        }
        if self.start + self.len == self.storage.len() {
            self.storage
                .copy_within(self.start..self.start + self.len, 0);
            self.start = 0;
        }
        let index = self.start + self.len;
        let previous = if self.len == 0 {
            0
        } else {
            self.storage[index - 1].key
        };
        self.storage[index] = entry;
        self.len += 1;
        self.heap |= entry.key < previous;
        if self.heap {
            let entries = &mut self.storage[self.start..self.start + self.len];
            let mut child = entries.len() - 1;
            while child > 0 {
                let parent = (child - 1) / 2;
                if entries[parent].key <= entry.key {
                    break;
                }
                entries.swap(parent, child);
                child = parent;
            }
        }
        Ok(())
    }

    fn extract(&mut self) -> Option<i32> {
        let tag = self.minimum()?;
        self.len -= 1;
        if self.len == 0 {
            self.start = 0;
            self.heap = false;
        } else if !self.heap {
            self.start += 1;
        } else {
            let last = self.storage[self.start + self.len];
            let entries = &mut self.storage[self.start..self.start + self.len];
            entries[0] = last;
            let mut parent = 0;
            loop {
                let left = 2 * parent + 1;
                if left >= entries.len() {
                    break;
                }
                let right = left + 1;
                let child = if right < entries.len() && entries[right].key < entries[left].key {
                    right
                } else {
                    left
                };
                if entries[child].key >= last.key {
                    break;
                }
                entries.swap(parent, child);
                parent = child;
            }
        }
        Some(tag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peeks_and_extracts_tags_and_retains_order_with_equal_ascending_keys() {
        let mut storage = [PriorityQueueEntry::default(); 4];
        let mut queues = PriorityQueues::<1>::new();
        let queue = queues.create_pq(4, &mut storage).unwrap();
        assert_eq!(queues.min_pq(queue), Ok(None));
        assert_eq!(queues.extract_pq(queue), Ok(None));
        for tag in [65_537, -1, i32::MAX, i32::MIN] {
            queues.insert_pq(queue, tag, 1_000_000).unwrap();
        }
        assert_eq!(queues.insert_pq(queue, 0, 0), Err(Error::Capacity));
        assert_eq!(queues.min_pq(queue), Ok(Some(65_537)));
        assert_eq!(queues.min_pq(queue), Ok(Some(65_537)));
        assert_eq!(queues.extract_pq(queue), Ok(Some(65_537)));
        queues.insert_pq(queue, 17, i32::MAX).unwrap();
        for tag in [-1, i32::MAX, i32::MIN, 17] {
            assert_eq!(queues.extract_pq(queue), Ok(Some(tag)));
        }
        assert_eq!(queues.extract_pq(queue), Ok(None));
    }

    #[test]
    fn disorder_uses_oem_heap_ties_and_all_signed_keys() {
        let mut storage = [PriorityQueueEntry::default(); 7];
        let mut queues = PriorityQueues::<1>::new();
        let queue = queues.create_pq(7, &mut storage).unwrap();
        for (tag, key) in [(10, 3), (20, 3), (30, 3), (40, i32::MIN), (50, 3)] {
            queues.insert_pq(queue, tag, key).unwrap();
        }
        for tag in [40, 50, 20, 30, 10] {
            assert_eq!(queues.extract_pq(queue), Ok(Some(tag)));
        }
        for (tag, key) in [(0, i32::MAX), (1, 0x4_0000), (2, 0x3_ffff), (3, -1)] {
            queues.insert_pq(queue, tag, key).unwrap();
        }
        for tag in [3, 2, 1, 0] {
            assert_eq!(queues.extract_pq(queue), Ok(Some(tag)));
        }
    }

    #[test]
    fn capacity_delta_is_atomic_and_deleted_handles_stay_invalid() {
        let mut storage = [PriorityQueueEntry::default(); 5];
        let mut spare = [PriorityQueueEntry::default(); 1];
        let mut queues = PriorityQueues::<1>::new();
        let queue = queues.create_pq(2, &mut storage).unwrap();
        assert_eq!(queues.create_pq(1, &mut spare), Err(Error::Capacity));
        queues.insert_pq(queue, 7, 1).unwrap();
        assert_eq!(queues.size_pq(queue, 0), Ok(2));
        assert_eq!(queues.size_pq(queue, -1), Err(Error::Capacity));
        assert_eq!(queues.size_pq(queue, 4), Err(Error::Capacity));
        assert_eq!(queues.size_pq(queue, i32::MIN), Err(Error::Overflow));
        assert_eq!(queues.size_pq(queue, 0), Ok(2));
        assert_eq!(queues.size_pq(queue, 3), Ok(5));
        assert_eq!(queues.size_pq(queue, -3), Ok(2));
        assert_eq!(queues.min_pq(queue), Ok(Some(7)));

        let storage = queues.delete_pq(queue).unwrap();
        assert_eq!(storage.len(), 5);
        let new_queue = queues.create_pq(0, storage).unwrap();
        assert_ne!(queue, new_queue);
        assert_eq!(queues.insert_pq(new_queue, 7, 0), Err(Error::Capacity));
        assert_eq!(queues.size_pq(new_queue, 1), Ok(1));
        assert_eq!(queues.min_pq(queue), Err(Error::InvalidHandle));
        assert_eq!(queues.delete_pq(queue), Err(Error::InvalidHandle));
    }
}
