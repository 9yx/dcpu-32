use crate::{Error, Gdi};

const MAX_ENTRIES: usize = 10;
const MAX_NAME: usize = 255;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Namespace {
    Port,
    Device,
}

#[derive(Clone, Copy)]
struct Key<'a> {
    namespace: Namespace,
    name: &'a [u8],
}

#[derive(Clone, Copy)]
struct Entry {
    namespace: Namespace,
    start: usize,
    data_start: usize,
    end: usize,
}

pub(crate) struct EnvironmentStore<'a> {
    storage: Option<&'a mut [u8]>,
    entries: [Option<Entry>; MAX_ENTRIES],
    used: usize,
    null_port: [u8; MAX_NAME],
    null_port_len: usize,
}

impl<'a> EnvironmentStore<'a> {
    pub(crate) const fn new() -> Self {
        Self {
            storage: None,
            entries: [None; MAX_ENTRIES],
            used: 0,
            null_port: [0; MAX_NAME],
            null_port_len: 0,
        }
    }

    fn set_storage(&mut self, storage: &'a mut [u8]) -> Result<(), Error> {
        if self.used != 0 {
            return Err(Error::InUse);
        }
        u32::try_from(storage.len()).map_err(|_| Error::Overflow)?;
        self.storage = Some(storage);
        Ok(())
    }

    fn set_null_port(&mut self, name: Option<&[u8]>) -> Result<(), Error> {
        let name = name.map(port_name).transpose()?.unwrap_or_default();
        self.null_port[..name.len()].copy_from_slice(name);
        self.null_port_len = name.len();
        Ok(())
    }

    fn key<'key>(
        &self,
        port: Option<&'key [u8]>,
        device: Option<&'key [u8]>,
    ) -> Result<Option<Key<'key>>, Error> {
        if let Some(port) = port {
            let name = port_name(port)?;
            if !name.eq_ignore_ascii_case(&self.null_port[..self.null_port_len]) {
                return Ok(Some(Key {
                    namespace: Namespace::Port,
                    name,
                }));
            }
        }
        device
            .map(|name| {
                Ok(Key {
                    namespace: Namespace::Device,
                    name: valid_name(name)?,
                })
            })
            .transpose()
    }

    fn find(&self, key: Key<'_>) -> Option<(usize, Entry)> {
        let storage = self.storage.as_deref()?;
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| entry.map(|entry| (index, entry)))
            .find(|(_, entry)| {
                entry.namespace == key.namespace
                    && key
                        .name
                        .eq_ignore_ascii_case(&storage[entry.start..entry.data_start])
            })
    }

    fn read(&self, key: Key<'_>) -> Option<&[u8]> {
        let (_, entry) = self.find(key)?;
        Some(&self.storage.as_deref()?[entry.data_start..entry.end])
    }

    fn write(&mut self, key: Key<'_>, data: &[u8]) -> Result<i32, Error> {
        let previous = self.find(key);
        if data.is_empty() {
            if let Some((index, entry)) = previous {
                self.remove(index, entry);
            }
            return Ok(-1);
        }

        let count = i32::try_from(data.len()).map_err(|_| Error::Overflow)?;
        let (index, replaced) = if let Some((index, entry)) = previous {
            (index, entry.end - entry.start)
        } else {
            let index = self
                .entries
                .iter()
                .position(Option::is_none)
                .ok_or(Error::Capacity)?;
            (index, 0)
        };
        let start = self.used - replaced;
        let data_start = start.checked_add(key.name.len()).ok_or(Error::Overflow)?;
        let end = data_start.checked_add(data.len()).ok_or(Error::Overflow)?;
        let capacity = self.storage.as_deref().map_or(0, <[u8]>::len);
        if end > capacity {
            return Err(Error::Capacity);
        }

        if let Some((index, entry)) = previous {
            self.remove(index, entry);
        }
        let storage = self.storage.as_deref_mut().unwrap();
        storage[start..data_start].copy_from_slice(key.name);
        storage[data_start..end].copy_from_slice(data);
        self.entries[index] = Some(Entry {
            namespace: key.namespace,
            start,
            data_start,
            end,
        });
        self.used = end;
        Ok(count)
    }

    fn remove(&mut self, index: usize, removed: Entry) {
        let length = removed.end - removed.start;
        self.storage
            .as_deref_mut()
            .unwrap()
            .copy_within(removed.end..self.used, removed.start);
        self.entries[index] = None;
        for entry in self.entries.iter_mut().flatten() {
            if entry.start >= removed.end {
                entry.start -= length;
                entry.data_start -= length;
                entry.end -= length;
            }
        }
        self.used -= length;
    }
}

impl<'a> Gdi<'a> {
    /// Provide storage for the ten driver environments supported by OEM GDI.
    pub fn set_environment_storage(&mut self, storage: &'a mut [u8]) -> Result<(), Error> {
        self.environments.set_storage(storage)
    }

    /// Set the name that the platform configuration assigns to its null port.
    /// Environments for that port are indexed by device name.
    pub fn set_null_port(&mut self, name: Option<&[u8]>) -> Result<(), Error> {
        self.environments.set_null_port(name)
    }

    /// Store driver bytes and return the SDK's byte count, or -1 for deletion.
    /// CompuData's earlier binary returns a Boolean success for both operations.
    /// Null-port data starts with the NUL-terminated device name. An explicit
    /// device name is needed to delete that record.
    pub fn set_environment(
        &mut self,
        port: Option<&[u8]>,
        device: Option<&[u8]>,
        data: &[u8],
    ) -> Result<i32, Error> {
        let prefix = device_prefix(data);
        let key = self
            .environments
            .key(port, device.or(prefix))?
            .ok_or(Error::InvalidParameter)?;
        if key.namespace == Namespace::Device
            && !data.is_empty()
            && !prefix.is_some_and(|name| key.name.eq_ignore_ascii_case(name))
        {
            return Err(Error::InvalidParameter);
        }
        self.environments.write(key, data)
    }

    /// Copy the stored prefix that fits the output slice. For a null port, an
    /// explicit device name or a NUL-terminated name in the output is required.
    pub fn get_environment(
        &self,
        port: Option<&[u8]>,
        device: Option<&[u8]>,
        output: &mut [u8],
    ) -> Result<u32, Error> {
        let device = device.or_else(|| device_prefix(output));
        let Some(data) = self.environment_for_device(port, device)? else {
            return Ok(0);
        };
        let count = data.len().min(output.len());
        output[..count].copy_from_slice(&data[..count]);
        Ok(count as u32)
    }

    pub(crate) fn environment_for_device(
        &self,
        port: Option<&[u8]>,
        device: Option<&[u8]>,
    ) -> Result<Option<&[u8]>, Error> {
        Ok(self
            .environments
            .key(port, device)?
            .and_then(|key| self.environments.read(key)))
    }
}

pub(crate) fn port_name(name: &[u8]) -> Result<&[u8], Error> {
    valid_name(name.strip_suffix(b":").unwrap_or(name))
}

fn valid_name(name: &[u8]) -> Result<&[u8], Error> {
    if name.is_empty() || name.len() > MAX_NAME || name.contains(&0) {
        Err(Error::InvalidParameter)
    } else {
        Ok(name)
    }
}

fn device_prefix(data: &[u8]) -> Option<&[u8]> {
    let data = &data[..data.len().min(MAX_NAME + 1)];
    let end = data.iter().position(|&byte| byte == 0)?;
    (end != 0).then_some(&data[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_ports_copy_replace_and_remove_device_bytes() {
        let mut storage = [0; 64];
        let mut gdi = Gdi::new();
        assert_eq!(gdi.environment_for_device(None, None), Ok(None));
        gdi.set_environment_storage(&mut storage).unwrap();
        let original = [0, 255, 4, 3, 0];
        assert_eq!(gdi.set_environment(Some(b"LPT1:"), None, &original), Ok(5));
        assert_eq!(
            gdi.environment_for_device(Some(b"lpt1"), Some(b"Device")),
            Ok(Some(original.as_slice()))
        );
        let mut output = [9; 7];
        assert_eq!(
            gdi.get_environment(Some(b"lPt1:"), None, &mut output[..3]),
            Ok(3)
        );
        assert_eq!(output, [0, 255, 4, 9, 9, 9, 9]);
        assert_eq!(gdi.get_environment(Some(b"LPT1"), None, &mut output), Ok(5));
        assert_eq!(output, [0, 255, 4, 3, 0, 9, 9]);
        assert_eq!(gdi.set_environment(Some(b"FILE1:"), None, b"next"), Ok(4));
        assert_eq!(
            gdi.set_environment(Some(b"lpt1"), None, b"replacement"),
            Ok(11)
        );
        assert_eq!(
            gdi.environment_for_device(Some(b"file1"), None),
            Ok(Some(b"next".as_slice()))
        );
        assert_eq!(gdi.set_environment(Some(b"Lpt1:"), None, b""), Ok(-1));
        assert_eq!(gdi.get_environment(Some(b"LPT1"), None, &mut output), Ok(0));
        assert_eq!(output, [0, 255, 4, 3, 0, 9, 9]);
        assert_eq!(
            gdi.set_environment(Some(b":"), None, b"invalid name"),
            Err(Error::InvalidParameter)
        );
        assert_eq!(
            gdi.set_environment(Some(b"A\0B"), None, b"invalid name"),
            Err(Error::InvalidParameter)
        );
    }

    #[test]
    fn configured_null_port_indexes_environments_by_device_name() {
        let mut storage = [0; 128];
        let mut gdi = Gdi::new();
        gdi.set_environment_storage(&mut storage).unwrap();
        gdi.set_null_port(Some(b"NUL:")).unwrap();
        assert_eq!(
            gdi.set_environment(Some(b"nul"), None, b"Printer A\0\x10"),
            Ok(11)
        );
        assert_eq!(
            gdi.set_environment(None, Some(b"printer b"), b"Printer B\0\x20"),
            Ok(11)
        );
        assert_eq!(
            gdi.set_environment(Some(b"Printer A"), None, b"by port"),
            Ok(7)
        );
        assert_eq!(gdi.environment_for_device(Some(b"NUL:"), None), Ok(None));
        assert_eq!(gdi.environment_for_device(None, None), Ok(None));
        assert_eq!(
            gdi.environment_for_device(Some(b"printer a"), None),
            Ok(Some(b"by port".as_slice()))
        );
        let mut output = *b"PRINTER B\0?";
        assert_eq!(gdi.get_environment(Some(b"NUL"), None, &mut output), Ok(11));
        assert_eq!(&output, b"Printer B\0\x20");
        assert_eq!(
            gdi.set_environment(Some(b"NUL"), Some(b"Printer A"), &output),
            Err(Error::InvalidParameter)
        );
        assert_eq!(
            gdi.environment_for_device(None, Some(b"printer a")),
            Ok(Some(b"Printer A\0\x10".as_slice()))
        );
        assert_eq!(
            gdi.set_environment(Some(b"NUL:"), Some(b"Printer B"), b""),
            Ok(-1)
        );
        assert_eq!(
            gdi.get_environment(None, Some(b"Printer B"), &mut output),
            Ok(0)
        );
        assert_eq!(
            gdi.get_environment(None, Some(b"Printer A"), &mut output),
            Ok(11)
        );
        assert_eq!(&output, b"Printer A\0\x10");
    }

    #[test]
    fn capacity_failure_is_atomic_and_removed_storage_is_reusable() {
        let mut storage = [0; 25];
        let mut replacement_storage = [0; 32];
        let mut gdi = Gdi::new();
        assert_eq!(
            gdi.set_environment(Some(b"P"), None, b"A"),
            Err(Error::Capacity)
        );
        gdi.set_environment_storage(&mut storage).unwrap();
        for name in b"0123456789" {
            assert_eq!(
                gdi.set_environment(Some(core::slice::from_ref(name)), None, b"A"),
                Ok(1)
            );
        }
        assert_eq!(
            gdi.set_environment(Some(b"X"), None, b"too many"),
            Err(Error::Capacity)
        );
        assert_eq!(
            gdi.set_environment(Some(b"5"), None, b"too long"),
            Err(Error::Capacity)
        );
        assert_eq!(
            gdi.set_environment_storage(&mut replacement_storage),
            Err(Error::InUse)
        );
        for name in b"0123456789" {
            assert_eq!(
                gdi.environment_for_device(Some(core::slice::from_ref(name)), None),
                Ok(Some(b"A".as_slice()))
            );
        }
        assert_eq!(gdi.set_environment(Some(b"3"), None, b""), Ok(-1));
        assert_eq!(gdi.set_environment(Some(b"X"), None, b"123456"), Ok(6));
        assert_eq!(
            gdi.environment_for_device(Some(b"X"), None),
            Ok(Some(b"123456".as_slice()))
        );
        assert_eq!(
            gdi.environment_for_device(Some(b"9"), None),
            Ok(Some(b"A".as_slice()))
        );
    }
}
