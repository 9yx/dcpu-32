//! Storage behind BPF file descriptions in the POSIX broker.
use crate::{allocator::Buffer, E2BIG, EEXIST, EINVAL, ENOENT, ENOMEM};

// Internal TEST_RUN encoding: two little-endian u16 GSO fields replace the
// first four discarded MAC-address bytes. EtherType and payload stay in place.
pub(crate) const TEST_RUN_GSO: u32 = 0xfffe;
// Extended encoding also puts priority and ingress_ifindex in bytes 4..12.
pub(crate) const TEST_RUN_METADATA: u32 = 0xfffd;
pub(crate) const TEST_ETHERNET_HEADER: usize = 14;

pub(crate) const TRACE_ATTACH_SELF: u32 = 0x44500001;
// Architecture-specific sample context: pid, tid, interrupted user PC.
pub const CPU_SAMPLE: u32 = 0x44500002;
// Timer, scheduler and POSIX latency records with four read-only u64 durations.
pub const PROFILE_EVENT: u32 = 0x44500005;
pub(crate) const CPU_READ_V1: u32 = 0x44500003;
pub(crate) const CPU_READ: u32 = 0x44500004;
pub(crate) const CPU_READ_RING: u32 = 0x44500006;
pub(crate) const SOCKET_FILTER: u32 = 1;
pub(crate) const TRACEPOINT: u32 = 5;

pub(crate) enum Object {
    Map(Map),
    Program(Program),
}

impl Object {
    /// Linux UAPI info prefixes. The syscall returns the number of fields' bytes available.
    pub fn info(&self, out: &mut [u8; 40]) -> usize {
        match self {
            Self::Map(map) => {
                let fields = [
                    map.kind,
                    map.id,
                    map.key as u32,
                    map.value as u32,
                    map.capacity as u32,
                    0,
                ];
                out[..24].copy_from_slice(fields.map(u32::to_le_bytes).as_flattened());
                out[24..40].copy_from_slice(&map.name);
                40
            }
            Self::Program(program) => {
                out[..8].copy_from_slice([program.kind, program.id].map(u32::to_le_bytes).as_flattened());
                8
            }
        }
    }
}

pub(crate) struct Program {
    pub kind: u32,
    pub id: u32,
    pub code: Buffer<u8>,
    // The pinned file descriptions keep relocated map indices valid after close.
    pub maps: Buffer<crate::descriptors::OpenFile>,
}

pub(crate) struct Map {
    pub id: u32,
    name: [u8; 16],
    kind: u32,
    oldest: usize,
    count: usize,
    pub frozen: bool,
    pub key: usize,
    pub value: usize,
    capacity: usize,
    // Array values are dense. Hash entries contain a key followed by a value.
    bytes: Buffer<u8>,
}
impl Map {
    pub fn new(kind: u32, key: usize, value: usize, capacity: usize) -> Result<Self, u32> {
        if !matches!(kind, 1 | 2 | 22 | 23)
            || capacity == 0
            || (key == 0) != matches!(kind, 22 | 23)
            || value == 0
            || (kind == 2 && key != 4)
        {
            return Err(EINVAL);
        }
        if key > u16::MAX as usize
            || value > u16::MAX as usize
            || key + value > dcpu32_os_abi::IO_BUFFER_MAX - 12
        {
            return Err(E2BIG);
        }
        let mut bytes = Buffer::new();
        if kind != 1 {
            let len = capacity.checked_mul(value).ok_or(ENOMEM)?;
            bytes.resize(len, 0)?;
        }
        Ok(Self {
            id: 0,
            name: [0; 16],
            kind,
            oldest: 0,
            count: 0,
            frozen: false,
            key,
            value,
            capacity,
            bytes,
        })
    }
    pub fn set_name(&mut self, field: &[u8; 16]) -> Result<(), u32> {
        let end = field.iter().position(|&b| b == 0).ok_or(EINVAL)?;
        let name = &field[..end];
        if !name
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
        {
            return Err(EINVAL);
        }
        self.name.fill(0);
        self.name[..end].copy_from_slice(name);
        Ok(())
    }
    fn stride(&self) -> usize {
        if self.kind == 2 {
            self.value
        } else {
            self.key + self.value
        }
    }
    fn index(&self, key: &[u8]) -> Option<usize> {
        if self.key == 0 {
            if self.count == 0 || !key.is_empty() {
                return None;
            }
            return Some(if self.kind == 22 {
                self.oldest
            } else {
                (self.oldest + self.count - 1) % self.capacity
            });
        }
        if self.kind == 2 {
            let index = u32::from_le_bytes(key.try_into().ok()?) as usize;
            (index < self.capacity).then_some(index)
        } else {
            self.bytes
                .chunks_exact(self.stride())
                .position(|entry| &entry[..self.key] == key)
        }
    }
    pub fn lookup(&self, key: &[u8]) -> Result<&[u8], u32> {
        let end = (self.index(key).ok_or(ENOENT)? + 1) * self.stride();
        Ok(&self.bytes[end - self.value..end])
    }
    pub fn lookup_mut(&mut self, key: &[u8]) -> Option<&mut [u8]> {
        let end = (self.index(key)? + 1) * self.stride();
        Some(&mut self.bytes[end - self.value..end])
    }
    pub fn update(&mut self, key: &[u8], value: &[u8], flags: u32) -> Result<(), u32> {
        if flags > 2 || key.len() != self.key || value.len() != self.value {
            return Err(EINVAL);
        }
        if self.key == 0 {
            if flags == 1 {
                return Err(EINVAL);
            }
            if self.count == self.capacity && flags == 0 {
                return Err(E2BIG);
            }
            let slot = (self.oldest + self.count) % self.capacity;
            let start = slot * self.value;
            self.bytes[start..start + self.value].copy_from_slice(value);
            if self.count == self.capacity {
                self.oldest = (self.oldest + 1) % self.capacity;
            } else {
                self.count += 1;
            }
            return Ok(());
        }
        let stride = self.stride();
        if let Some(idx) = self.index(key) {
            if flags == 1 {
                return Err(EEXIST);
            }
            let end = (idx + 1) * stride;
            self.bytes[end - self.value..end].copy_from_slice(value);
        } else {
            if self.kind == 2 {
                return Err(E2BIG);
            }
            if flags == 2 {
                return Err(ENOENT);
            }
            let pos = self.bytes.len();
            if pos / stride >= self.capacity {
                return Err(E2BIG);
            }
            self.bytes
                .resize(pos.checked_add(stride).ok_or(ENOMEM)?, 0)?;
            self.bytes[pos..pos + self.key].copy_from_slice(key);
            self.bytes[pos + self.key..].copy_from_slice(value);
        }
        Ok(())
    }
    pub fn delete(&mut self, key: &[u8]) -> Result<(), u32> {
        if self.kind != 1 {
            return Err(EINVAL);
        }
        let idx = self.index(key).ok_or(ENOENT)?;
        self.remove_entry(idx);
        Ok(())
    }
    pub fn lookup_and_delete(&mut self, key: &[u8]) -> Result<Buffer<u8>, u32> {
        if self.kind == 2 {
            // Linux returns its internal ENOTSUPP for this command on arrays.
            return Err(524);
        }
        let idx = self.index(key).ok_or(ENOENT)?;
        let end = (idx + 1) * self.stride();
        let mut value = Buffer::new();
        value.extend(&self.bytes[end - self.value..end])?;
        self.remove_entry(idx);
        Ok(value)
    }
    fn remove_entry(&mut self, idx: usize) {
        if self.key == 0 {
            if self.kind == 22 {
                self.oldest = (self.oldest + 1) % self.capacity;
            }
            self.count -= 1;
            return;
        }
        let stride = self.stride();
        self.bytes.copy_within((idx + 1) * stride.., idx * stride);
        let len = self.bytes.len() - stride;
        self.bytes.truncate(len);
    }
    pub fn next_key(&self, previous: &[u8], out: &mut [u8]) -> Result<(), u32> {
        if self.key == 0 {
            return Err(EINVAL);
        }
        let idx = self.index(previous).map_or(0, |i| i + 1);
        let stride = self.stride();
        if idx >= self.bytes.len() / stride {
            return Err(ENOENT);
        }
        if self.kind == 2 {
            out.copy_from_slice(&(idx as u32).to_le_bytes());
        } else {
            out.copy_from_slice(&self.bytes[idx * stride..idx * stride + self.key]);
        }
        Ok(())
    }
}

impl crate::ebpf_vm::Maps for [Option<Object>; crate::descriptors::LINUX_OBJECTS] {
    fn sizes(&self, id: u32) -> Option<(usize, usize)> {
        let Object::Map(map) = self.get(id as usize)?.as_ref()? else {
            return None;
        };
        Some((map.key, map.value))
    }
    fn lookup(&self, id: u32, key: &[u8]) -> Option<&[u8]> {
        let Object::Map(map) = self.get(id as usize)?.as_ref()? else {
            return None;
        };
        map.lookup(key).ok()
    }
    fn lookup_mut(&mut self, id: u32, key: &[u8]) -> Option<&mut [u8]> {
        let Object::Map(map) = self.get_mut(id as usize)?.as_mut()? else {
            return None;
        };
        map.lookup_mut(key)
    }
    fn update(&mut self, id: u32, key: &[u8], value: &[u8], flags: u64) -> Result<(), u32> {
        let Some(Some(Object::Map(map))) = self.get_mut(id as usize) else {
            return Err(EINVAL);
        };
        map.update(key, value, u32::try_from(flags).map_err(|_| EINVAL)?)
    }
    fn read_sequence(&mut self, id: u32, dst: &mut [u8], pop: bool) -> Result<(), u32> {
        let Some(Some(Object::Map(map))) = self.get_mut(id as usize) else {
            return Err(EINVAL);
        };
        if map.key != 0 || dst.len() != map.value {
            return Err(EINVAL);
        }
        let Some(idx) = map.index(&[]) else {
            dst.fill(0);
            return Err(ENOENT);
        };
        let start = idx * map.value;
        dst.copy_from_slice(&map.bytes[start..start + map.value]);
        if pop {
            map.remove_entry(idx);
        }
        Ok(())
    }
    fn delete(&mut self, id: u32, key: &[u8]) -> Result<(), u32> {
        let Some(Some(Object::Map(map))) = self.get_mut(id as usize) else {
            return Err(EINVAL);
        };
        map.delete(key)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn socket_program_uses_array_lookup_and_updates_persistent_value() {
        let mut objects = [const { None }; crate::descriptors::LINUX_OBJECTS];
        objects[3] = Some(Object::Map(Map::new(2, 4, 4, 1).unwrap()));
        let mut code = [0u8; 96];
        let insns: [(u8, u8, i16, i32); 12] = [
            (0x62, 10, -4, 0),
            (0x18, 0x11, 0, 3),
            (0, 0, 0, 0),
            (0xbf, 0xa2, 0, 0),
            (0x07, 2, 0, -4),
            (0x85, 0, 0, 1),
            (0x15, 0, 4, 0),
            (0x61, 0x01, 0, 0),
            (0x07, 1, 0, 1),
            (0x63, 0x10, 0, 0),
            (0xbf, 0x10, 0, 0),
            (0x95, 0, 0, 0),
        ];
        for (out, (op, regs, off, imm)) in code.chunks_exact_mut(8).zip(insns) {
            out[0] = op;
            out[1] = regs;
            out[2..4].copy_from_slice(&off.to_le_bytes());
            out[4..].copy_from_slice(&imm.to_le_bytes());
        }
        for result in 1..=2 {
            assert_eq!(
                crate::ebpf_vm::execute_with_maps(&code, &[], &mut objects),
                Some(result)
            );
        }
        code[6 * 8] = 0xb7;
        assert!(!crate::ebpf_vm::validate_with_maps(&code, &objects));
    }
    #[test]
    fn hash_updates_obey_flags_and_deletion_keeps_other_keys() {
        let mut map = Map::new(1, 1, 1, 2).unwrap();
        assert_eq!(map.update(b"a", b"1", 2), Err(ENOENT));
        map.update(b"a", b"1", 1).unwrap();
        assert_eq!(map.update(b"a", b"2", 1), Err(EEXIST));
        map.update(b"b", b"2", 0).unwrap();
        assert_eq!(map.update(b"c", b"3", 0), Err(E2BIG));
        map.delete(b"a").unwrap();
        assert_eq!(map.lookup(b"b"), Ok(&b"2"[..]));
        let mut out = [0];
        map.next_key(b"a", &mut out).unwrap();
        assert_eq!(&out, b"b");
        assert_eq!(map.next_key(b"b", &mut out), Err(ENOENT));
    }
    #[test]
    fn array_slots_exist_and_start_zeroed() {
        let mut map = Map::new(2, 4, 8, 2).unwrap();
        let k = 1u32.to_le_bytes();
        assert_eq!(map.lookup(&k), Ok(&[0; 8][..]));
        assert_eq!(map.update(&k, &[1; 8], 1), Err(EEXIST));
        assert_eq!(map.delete(&k), Err(EINVAL));
        assert_eq!(map.update(&2u32.to_le_bytes(), &[1; 8], 0), Err(E2BIG));
    }
}
