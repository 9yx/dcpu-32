//! Process-local spool manager control and accounting.

use super::SpoolError;
use core::num::NonZeroU32;

const MAX_PORTS: usize = 5;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SpoolPort<'a> {
    pub destination: &'a [u8],
    pub printer: Option<&'a [u8]>,
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ManagerHandle(u32);

impl ManagerHandle {
    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// The OEM control operations have native typed arguments. Port names and
/// their associated printer names stay valid for the lifetime of the spooler.
pub enum GetSpoolJob<'a> {
    /// 0x14, the configured port and printer pairs.
    ListPorts,
    /// 0x15 with a nonzero destination for manager notifications.
    Register { endpoint: NonZeroU32 },
    /// 0x15 with no destination, authorized by the active registration.
    Unregister { manager: ManagerHandle },
    /// 0x19, the number of configured port-to-printer associations.
    ConfiguredPrinterCount,
    /// 0x1B, publish the manager's accounting of bytes awaiting output.
    SetPendingBytes { manager: ManagerHandle, bytes: u32 },
    /// 0x1C, reload the configured associations while keeping the manager.
    RefreshPorts {
        manager: ManagerHandle,
        ports: &'a [SpoolPort<'a>],
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpoolControlReply<'a> {
    Ports(&'a [SpoolPort<'a>]),
    Registered(ManagerHandle),
    PrinterCount(u32),
    Done,
}

struct Registration {
    handle: ManagerHandle,
    endpoint: NonZeroU32,
}

pub(super) struct Manager<'a> {
    ports: &'a [SpoolPort<'a>],
    registration: Option<Registration>,
    next_handle: u32,
    pub(super) pending_bytes: u32,
}

impl<'a> Manager<'a> {
    pub(super) const fn new() -> Self {
        Self {
            ports: &[],
            registration: None,
            next_handle: 1,
            pending_bytes: 0,
        }
    }

    pub(super) fn set_ports<E>(&mut self, ports: &'a [SpoolPort<'a>]) -> Result<(), SpoolError<E>> {
        if ports.len() > MAX_PORTS {
            return Err(SpoolError::Capacity);
        }
        for (index, port) in ports.iter().enumerate() {
            if !valid_name(port.destination)
                || port.printer.is_some_and(|name| !valid_name(name))
                || ports[..index]
                    .iter()
                    .any(|other| other.destination == port.destination)
            {
                return Err(SpoolError::InvalidPort);
            }
        }
        self.ports = ports;
        Ok(())
    }

    pub(super) fn endpoint(&self) -> Option<NonZeroU32> {
        self.registration.as_ref().map(|entry| entry.endpoint)
    }

    fn check<E>(&self, manager: ManagerHandle) -> Result<(), SpoolError<E>> {
        match self.registration.as_ref() {
            Some(entry) if entry.handle == manager => Ok(()),
            _ => Err(SpoolError::InvalidManager),
        }
    }

    pub(super) fn control<E>(
        &mut self,
        request: GetSpoolJob<'a>,
    ) -> Result<SpoolControlReply<'a>, SpoolError<E>> {
        let reply = match request {
            GetSpoolJob::ListPorts => SpoolControlReply::Ports(self.ports),
            GetSpoolJob::Register { endpoint } => {
                if self.registration.is_some() {
                    return Err(SpoolError::ManagerRegistered);
                }
                let handle = ManagerHandle(self.next_handle);
                self.next_handle = self
                    .next_handle
                    .checked_add(1)
                    .ok_or(SpoolError::Overflow)?;
                self.registration = Some(Registration { handle, endpoint });
                SpoolControlReply::Registered(handle)
            }
            GetSpoolJob::Unregister { manager } => {
                self.check(manager)?;
                self.registration = None;
                self.pending_bytes = 0;
                SpoolControlReply::Done
            }
            GetSpoolJob::ConfiguredPrinterCount => {
                let count = self
                    .ports
                    .iter()
                    .filter(|port| port.printer.is_some())
                    .count();
                SpoolControlReply::PrinterCount(count as u32)
            }
            GetSpoolJob::SetPendingBytes { manager, bytes } => {
                self.check(manager)?;
                self.pending_bytes = bytes;
                SpoolControlReply::Done
            }
            GetSpoolJob::RefreshPorts { manager, ports } => {
                self.check(manager)?;
                self.set_ports(ports)?;
                SpoolControlReply::Done
            }
        };
        Ok(reply)
    }
}

fn valid_name(name: &[u8]) -> bool {
    !name.is_empty() && !name.contains(&0)
}
