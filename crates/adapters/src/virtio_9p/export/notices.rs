//! Native events are attached exclusively to identities pinned by export fids.
use super::{Input, EINVAL};
use rustix::{
    fd::OwnedFd,
    fs::inotify::{self, CreateFlags, WatchFlags},
};
use std::{collections::BTreeMap, fs::File, os::fd::AsRawFd};

#[derive(Default)]
pub(super) struct Notices(BTreeMap<u32, Instance>);

struct Instance {
    fd: OwnedFd,
    guest: BTreeMap<i32, i32>,
}

impl Notices {
    pub fn request(
        &mut self,
        file: &File,
        mut input: Input<'_>,
        capacity: usize,
    ) -> Result<Vec<u8>, u32> {
        let op = input.u32()?;
        let instance = input.u32()?;
        let wd = input.u32()? as i32;
        let mask = input.u32()?;
        let count = (input.u32()? as usize).min(capacity.checked_sub(4).ok_or(EINVAL)?);
        input.end()?;
        if instance >= 32 {
            return Err(EINVAL);
        }
        let mut bytes = vec![0; 4];
        match op {
            0 if wd > 0 && count >= 4 => {
                let install = |watch: &mut Instance| -> Result<i32, u32> {
                    // Following the procfs link binds to the pinned file identity.
                    let flags = WatchFlags::from_bits(mask & 0xb400_0fff).ok_or(EINVAL)?;
                    let native = inotify::add_watch(
                        &watch.fd,
                        format!("/proc/self/fd/{}", file.as_raw_fd()),
                        flags,
                    )
                    .map_err(err)?;
                    // A fired one-shot can be re-added before its IN_IGNORED
                    // record reaches the guest. The native wd distinguishes
                    // the new watch from an in-place mask update.
                    Ok(*watch.guest.entry(native).or_insert(wd))
                };
                let selected = match self.0.entry(instance) {
                    std::collections::btree_map::Entry::Occupied(mut entry) => {
                        install(entry.get_mut())?
                    }
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        let fd = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)
                            .map_err(err)?;
                        let mut watch = Instance {
                            fd,
                            guest: BTreeMap::new(),
                        };
                        let selected = install(&mut watch)?;
                        entry.insert(watch);
                        selected
                    }
                };
                bytes[..4].copy_from_slice(&4u32.to_le_bytes());
                bytes.extend_from_slice(&selected.to_le_bytes());
            }
            1 => {
                let watch = self.0.get(&instance).ok_or(EINVAL)?;
                let native = watch
                    .guest
                    .iter()
                    .find(|(_, guest)| **guest == wd)
                    .ok_or(EINVAL)?
                    .0;
                inotify::remove_watch(&watch.fd, *native).map_err(err)?;
            }
            2 => {
                let watch = self.0.get_mut(&instance).ok_or(EINVAL)?;
                bytes.resize(4 + count, 0);
                let n = match rustix::io::read(&watch.fd, &mut bytes[4..]) {
                    Ok(n) => n,
                    Err(rustix::io::Errno::AGAIN) => 0,
                    Err(e) => return Err(err(e)),
                };
                bytes.truncate(4 + n);
                bytes[..4].copy_from_slice(&(n as u32).to_le_bytes());
                let mut at = 4;
                while at < bytes.len() {
                    let header = bytes.get_mut(at..at + 16).ok_or(EINVAL)?;
                    let native = i32::from_ne_bytes(header[..4].try_into().unwrap());
                    let mask = u32::from_ne_bytes(header[4..8].try_into().unwrap());
                    let cookie = u32::from_ne_bytes(header[8..12].try_into().unwrap());
                    let len = u32::from_ne_bytes(header[12..16].try_into().unwrap());
                    let guest = if native == -1 {
                        -1
                    } else {
                        *watch.guest.get(&native).ok_or(EINVAL)?
                    };
                    header[..4].copy_from_slice(&guest.to_le_bytes());
                    header[4..8].copy_from_slice(&mask.to_le_bytes());
                    header[8..12].copy_from_slice(&cookie.to_le_bytes());
                    header[12..16].copy_from_slice(&len.to_le_bytes());
                    if mask & 0x8000 != 0 {
                        watch.guest.remove(&native);
                    }
                    at += 16 + len as usize;
                }
            }
            3 => {
                self.0.remove(&instance);
            }
            _ => return Err(EINVAL),
        }
        Ok(bytes)
    }
}

fn err(e: rustix::io::Errno) -> u32 {
    e.raw_os_error() as u32
}
