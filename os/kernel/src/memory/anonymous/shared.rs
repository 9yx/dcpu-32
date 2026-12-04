//! Publish read-only object pages from the POSIX service's staging window.

use super::{
    file_end, protection, range, rounded_length, FramePool, PageGrant, Ram, Tables, VmRequest, EACCES, EINVAL,
    EFAULT, ENOMEM, EOF_EXTENT, FILE_END, FRAME, PAGE,
};
use core::ptr;
use dcpu32_os_abi::{
    vm::{FILE_MAPPING_SLOTS, MAP_FIXED, PROT_WRITE},
    RLIM_INFINITY,
};

const EAGAIN: u32 = 11;

impl Tables {
    pub(super) fn map_shared(&self, request: VmRequest, frames: &mut FramePool) -> Result<u32, u32> {
        let backing = request.backing.ok_or(EINVAL)?;
        let length = rounded_length(request.length)?;
        if request.flags & !MAP_FIXED != 0
            || backing.bytes > length
            || backing.offset % u64::from(PAGE) != 0
            || backing.offset.checked_add(u64::from(length)).is_none()
            || !(1..=FILE_MAPPING_SLOTS as u32).contains(&backing.lease)
        {
            return Err(EINVAL);
        }
        let lease = backing.lease;
        if !frames.unused_lease(lease) && !frames.read_only_lease(lease) {
            return Err(EINVAL);
        }
        if request.protection & PROT_WRITE != 0 {
            return Err(EACCES);
        }
        let rights = protection(request.protection)?;
        let target = if request.flags & MAP_FIXED != 0 {
            range(request.address, length)?
        } else {
            self.find(request.address, length)?
        };
        let source = if backing.staging == 0 {
            None
        } else {
            if backing.root == self.root {
                return Err(EFAULT);
            }
            range(backing.staging, rounded_length(backing.bytes)?)?;
            Some(Tables {
                ram: Ram { base: self.ram.base, limit: self.ram.limit },
                root: self.ram.frame(backing.root)?,
            })
        };

        let mut added = 0;
        let mut missing = false;
        for page in Self::pages(target.clone()) {
            let previous = self.mapping(page);
            if previous == 0 {
                added += 1;
            } else if self.grant(page, frames).is_anonymous_alias() {
                return Err(EINVAL);
            } else if !file_end(previous) && !frames.allocated(previous & FRAME) {
                return Err(EFAULT);
            }
            let offset = page - target.start;
            if offset < backing.bytes && frames.cached(lease, backing.offset + u64::from(offset)).is_none() {
                let Some(source) = source.as_ref() else {
                    missing = true;
                    continue;
                };
                let pte = source.mapping(backing.staging + offset);
                let frame = pte & FRAME;
                if pte & !FRAME != 0x17 || !frames.allocated(frame)
                    || frames.shared_refs(frame) != 0 || frames.frame_lease(frame) != 0
                {
                    return Err(EFAULT);
                }
            }
        }
        let has_end = (length - PAGE) >= backing.bytes;
        if self.missing_tables(&target, frames) + u32::from(has_end) > frames.available()
            || (added != 0 && request.address_limit != RLIM_INFINITY
                && self.ram.user_pages(self.root)? + added > request.address_limit / PAGE)
        {
            return Err(ENOMEM);
        }
        if missing {
            return Err(EAGAIN);
        }

        self.allocate_tables(&target, frames);
        frames.mark_read_only_lease(lease);
        let end_frame = has_end.then(|| self.end_extent(target.start, backing.offset, lease, frames));
        // A fixed replacement can cover the last old alias of a page needed
        // later in this range. Hold every future reference before replacing any.
        for offset in Self::pages(0..length) {
            if offset < backing.bytes {
                if let Some(frame) = frames.cached(lease, backing.offset + u64::from(offset)) { frames.retain_shared(frame); }
            }
        }
        for offset in Self::pages(0..length) {
            let initialized = backing.bytes.saturating_sub(offset).min(PAGE);
            let key = backing.offset + u64::from(offset);
            let pte = if initialized == 0 {
                let frame = end_frame.expect("EOF extent");
                frames.retain_shared(frame);
                frame | FILE_END | EOF_EXTENT | (rights & 0x0e)
            } else if let Some(frame) = frames.cached(lease, key) {
                frame | rights
            } else {
                let staging = source.as_ref().expect("validated staging");
                let from = staging.entry(backing.staging + offset).expect("validated staging PTE");
                staging.reset_mapping_lock(backing.staging + offset, frames);
                let frame = unsafe { from.replace(0) } & FRAME;
                if initialized < PAGE {
                    unsafe {
                        ptr::write_bytes(
                            self.ram.word(frame).cast::<u8>().add(initialized as usize),
                            0,
                            (PAGE - initialized) as usize,
                        )
                    };
                }
                frames.cache(frame, lease, key);
                frame | rights
            };
            self.replace_mapping(target.start + offset, pte, PageGrant::default(), frames);
        }
        if let Some(frame) = end_frame { frames.release(frame); }
        Ok(target.start)
    }
}
