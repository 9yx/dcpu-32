//! Network interface identity shared by the client ABI and 9P adapters.

pub const IF_NAMESIZE: usize = 16;
pub const INTERFACE_BYTES: usize = 4 + IF_NAMESIZE;

#[derive(Clone, Copy)]
pub struct InterfaceInfo {
    index: u32,
    name: [u8; IF_NAMESIZE],
}

impl InterfaceInfo {
    pub fn new(index: u32, name: &[u8]) -> Option<Self> {
        if index == 0 || name.is_empty() || name.len() >= IF_NAMESIZE
            || !name.iter().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        {
            return None;
        }
        let mut result = Self { index, name: [0; IF_NAMESIZE] };
        result.name[..name.len()].copy_from_slice(name);
        Some(result)
    }

    pub fn index(&self) -> u32 {
        self.index
    }

    pub fn name(&self) -> &[u8] {
        let end = self.name.iter().position(|&byte| byte == 0).unwrap();
        &self.name[..end]
    }

    pub fn to_wire(self) -> [u8; INTERFACE_BYTES] {
        let mut bytes = [0; INTERFACE_BYTES];
        bytes[..4].copy_from_slice(&self.index.to_le_bytes());
        bytes[4..].copy_from_slice(&self.name);
        bytes
    }

    pub(crate) fn from_wire(bytes: &[u8; INTERFACE_BYTES]) -> Option<Self> {
        let index = u32::from_le_bytes(bytes[..4].try_into().unwrap());
        let name = &bytes[4..];
        Self::new(index, &name[..name.iter().position(|&byte| byte == 0)?])
    }
}

/// Return the Ethernet interface configured by the network service, if present.
#[cfg(target_arch = "dcpu32")]
pub fn network_interface() -> Result<Option<InterfaceInfo>, u32> {
    let mut buffer = [0; INTERFACE_BYTES];
    let length = unsafe {
        crate::transport::call_buffer(crate::protocol::NETWORK_INTERFACE, 0, buffer.as_mut_ptr(), buffer.len())
    }?;
    match length {
        0 => Ok(None),
        INTERFACE_BYTES => InterfaceInfo::from_wire(&buffer).map(Some).ok_or(crate::EIO),
        _ => Err(crate::EIO),
    }
}
