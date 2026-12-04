//! A POSIX transaction may lend a small service buffer to its device backend.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Slice {
    owner: u32,
    address: u32,
    size: u32,
    writable: bool,
}

impl Kernel {
    pub(super) fn publish_request_slice(
        &mut self,
        owner: u32,
        [address, size, writable, _]: [u32; 4],
    ) {
        let Some(slot) = self.transaction_owner() else {
            return;
        };
        if self.tasks[slot].pid != owner
            || address == 0
            || size == 0
            || size > 64
            || writable > 1
            || address.checked_add(size).is_none()
        {
            return self.tasks[SERVER].error(EINVAL);
        }
        self.request_slice = Some(Slice {
            owner,
            address,
            size,
            writable: writable != 0,
        });
        self.tasks[SERVER].frame.complete(0, 0, [0; 4]);
    }
    pub(super) fn access_request_slice(
        &mut self,
        recipient: usize,
        local: u32,
        [write, len, offset, _]: [u32; 4],
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let result = (|| {
            let slice = self.request_slice.ok_or(EPERM)?;
            let owner = self.reply_owner[SERVER].ok_or(EPERM)?;
            if self.tasks[owner].pid != slice.owner
                || self.tasks[owner].state != State::AwaitingReply
            {
                return Err(EPERM);
            }
            if recipient != SERVER
                && !(recipient == GRAPHICS_SLOT
                    && self.services & BOOT_GRAPHICS != 0
                    && self.reply_owner[recipient] == Some(SERVER)
                    && self.tasks[SERVER].state == State::AwaitingReply)
            {
                return Err(EPERM);
            }
            if write > 1 || len == 0 || offset.checked_add(len).is_none_or(|end| end > slice.size) {
                return Err(EINVAL);
            }
            if write != 0 && !slice.writable {
                return Err(EPERM);
            }
            let local = (self.tasks[recipient].frame.root, local);
            let shared = (self.tasks[SERVER].frame.root, slice.address + offset);
            let ((source_root, source), (destination_root, destination)) = if write != 0 {
                (local, shared)
            } else {
                (shared, local)
            };
            transfer(BufferOperation::Copy(BufferCopy {
                source_root,
                source,
                destination_root,
                destination,
                len,
            }))
        })();
        match result {
            Ok(()) => self.tasks[recipient].frame.complete(0, 0, [0; 4]),
            Err(error) => self.tasks[recipient].error(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forwarded_read_grant_is_bounded_and_expires_with_the_client_transaction() {
        let mut k=Kernel::new();
        k.start(&[[0x1000,0,0],[0x2000,0,0],[0x3000,0,0],[0x4000,0,0]],BOOT_ARCHIVE|BOOT_GRAPHICS);
        let tid=k.tasks[CLIENT].pid;
        k.current=SERVER;k.tasks[SERVER].frame.regs[A]=tid;
        k.tasks[CLIENT].state=State::AwaitingReply;k.reply_owner[SERVER]=Some(CLIENT);
        k.publish_request_slice(tid,[0x7000,64,0,0]);
        k.tasks[SERVER].state=State::AwaitingReply;k.reply_owner[GRAPHICS_SLOT]=Some(SERVER);
        let mut transferred=false;
        k.access_request_slice(GRAPHICS_SLOT,0x8100,[0,16,5,0],&mut |op| {
            let BufferOperation::Copy(copy)=op else{unreachable!()};
            assert_eq!((copy.source_root,copy.source,copy.destination_root,copy.destination,copy.len),(0x2000,0x7005,0x4000,0x8100,16));transferred=true;Ok(())
        });
        assert!(transferred);
        for (recipient,words,errno) in [(GRAPHICS_SLOT,[1,64,0,0],EPERM),(GRAPHICS_SLOT,[0,2,63,0],EINVAL),(ARCHIVE_SLOT,[0,1,0,0],EPERM)] {
            k.access_request_slice(recipient,0x9000,words,&mut |_|panic!("unexpected memory copy"));
            assert_eq!(k.tasks[recipient].frame.payload()[0],errno);
        }
        k.reply_owner[SERVER]=None;
        k.access_request_slice(GRAPHICS_SLOT,0x9000,[0,1,0,0],&mut |_|panic!("expired memory copy"));
        assert_eq!(k.tasks[GRAPHICS_SLOT].frame.payload()[0],EPERM);
    }
}
