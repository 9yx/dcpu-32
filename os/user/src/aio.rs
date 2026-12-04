//! Asynchronous regular-file requests in the application process.
mod queue;
#[cfg(target_arch = "dcpu32")]
mod notification;
#[cfg(target_arch = "dcpu32")]
mod worker;

pub use queue::Cancellation;
pub(crate) use queue::CAPACITY as LIST_MAX;
pub(crate) const PRIO_DELTA_MAX: i32 = 0;
#[cfg(target_arch = "dcpu32")]
pub(crate) use notification::Notification;
#[cfg(target_arch = "dcpu32")]
pub use worker::{cancel, status, submit, take, wait, Operation};
#[cfg(target_arch = "dcpu32")]
pub(crate) use worker::{cancel_fd, reset_in_child, submit_batch, submit_notified, wait_batch, wait_keys, BatchRequest};
