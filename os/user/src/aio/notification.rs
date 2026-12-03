use crate::{signal::signal_bit, transport::invoke, EINVAL, EIO};
use dcpu32_os_abi::signal::AIO_SIGNAL;

#[derive(Clone, Copy)]
pub(crate) struct SignalNotification {
    number: u32,
    value: u32,
}

impl SignalNotification {
    pub(crate) fn new(number: i32, value: u32) -> Result<Self, u32> {
        signal_bit(number).ok_or(EINVAL)?;
        Ok(Self { number: number as u32, value })
    }

    pub(super) fn reserve(self) -> Result<ReservedSignal, u32> {
        call(0, 0)?;
        Ok(ReservedSignal(self))
    }
}

pub(super) struct ReservedSignal(SignalNotification);

impl ReservedSignal {
    pub(super) fn send(self) {
        call(self.0.number, self.0.value).expect("deliver reserved AIO signal");
        core::mem::forget(self);
    }
}

impl Drop for ReservedSignal {
    fn drop(&mut self) {
        call(u32::MAX, 0).expect("release reserved AIO signal");
    }
}

fn call(operation: u32, value: u32) -> Result<(), u32> {
    let reply = invoke(AIO_SIGNAL, operation, [value, 0, 0, 0]);
    match (reply.status, reply.words[0]) {
        (0, _) => Ok(()),
        (_, 0) => Err(EIO),
        (_, error) => Err(error),
    }
}
