//! Per-thread privilege sets and checked access to the guest C representation.
use super::{BufferOperation, Kernel, Task, UserIds};
use dcpu32_os_abi::capability as abi;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) struct Sets {
    pub(super) effective: u64,
    pub(super) permitted: u64,
    inheritable: u64,
}

impl Sets {
    pub(super) const NEW_NAMESPACE: Self = Self { effective: abi::SUPPORTED, permitted: abi::SUPPORTED, inheritable: 0 };
    fn from_ids(ids: UserIds) -> Self {
        Self {
            effective: if ids.effective == 0 {
                abi::SUPPORTED
            } else {
                0
            },
            permitted: if [ids.real, ids.effective, ids.saved].contains(&0) {
                abi::SUPPORTED
            } else {
                0
            },
            inheritable: 0,
        }
    }

    fn permits_change(self, next: Self) -> bool {
        let added = next.inheritable & !self.inheritable;
        next.effective & !next.permitted == 0
            && next.permitted & !self.permitted == 0
            && added & !abi::SUPPORTED == 0
            && (added & !self.permitted == 0 || self.effective & (1 << abi::SETPCAP) != 0)
    }
}

impl Task {
    pub(super) fn sets(&self) -> Sets {
        self.capabilities
            .unwrap_or_else(|| Sets::from_ids(self.user_ids))
    }

    pub(super) fn capable(&self, bit: u32) -> bool {
        self.user_namespace == 0 && self.sets().effective & (1 << bit) != 0
    }

    pub(super) fn change_capability_uids(&mut self, user: UserIds, root_uid: Option<u32>) {
        let Some(root) = root_uid else { return };
        let old = self.user_ids;
        let mut sets = self.sets();
        if [old.real, old.effective, old.saved].contains(&root)
            && ![user.real, user.effective, user.saved].contains(&root)
        {
            sets.permitted = 0;
            sets.effective = 0;
        } else if old.effective == root && user.effective != root {
            sets.effective = 0;
        } else if old.effective != root && user.effective == root {
            sets.effective = sets.permitted;
        }
        self.capabilities = Some(sets);
    }

    pub(super) fn exec_capabilities(&mut self, root_uid: Option<u32>) {
        let mut sets = self.sets();
        sets.permitted = if Some(self.user_ids.real) == root_uid || Some(self.user_ids.effective) == root_uid {
            if self.no_new_privs {
                sets.permitted
            } else {
                abi::SUPPORTED
            }
        } else {
            0
        };
        sets.effective = if Some(self.user_ids.effective) == root_uid {
            sets.permitted
        } else {
            0
        };
        self.capabilities = Some(sets);
    }
}

impl Kernel {
    pub(super) fn file_caps(&self, owner: usize, uid: u32, gid: u32, real: bool) -> u32 {
        let task = &self.tasks[owner];
        let ns = &self.user_namespaces[task.user_namespace as usize];
        if ns.maps[0].local(uid).is_none() {
            return 0;
        }
        let sets = task.sets();
        let caps = if !real { sets.effective } else if ns.root_uid() == Some(task.user_ids.real) {
            sets.permitted
        } else { 0 };
        let mapped = if ns.maps[1].local(gid).is_some() { abi::FILE_CAPS } else { 1 << abi::FOWNER };
        caps as u32 & mapped
    }

    pub(super) fn process_control(&mut self, caller: usize, op: u32, words: [u32; 4]) {
        use dcpu32_os_abi::process_control as ctl;
        let result = match (op, words) {
            (ctl::GET_SECCOMP, [0, 0, 0, 0]) => Ok(if self.tasks[caller].filter.is_some() {
                2
            } else {
                0
            }),
            (ctl::SET_NO_NEW_PRIVS, [1, 0, 0, 0]) => {
                self.tasks[caller].no_new_privs = true;
                Ok(0)
            }
            (ctl::GET_NO_NEW_PRIVS, [0, 0, 0, 0]) => Ok(u32::from(self.tasks[caller].no_new_privs)),
            (ctl::CALLER_ID_CAPABLE, [tid, bit, groups, 0]) if caller == super::SERVER
                && matches!((bit, groups), (abi::SETUID | abi::SETGID, 0) | (abi::SETGID, 1)) => {
                self.credential_reply_owner(tid).map(|owner| {
                    let task = &self.tasks[owner];
                    let ns = &self.user_namespaces[task.user_namespace as usize];
                    u32::from(task.sets().effective & (1 << bit) != 0 && (groups == 0 || ns.may_setgroups()))
                }).ok_or(3)
            }
            (ctl::CALLER_MAY_EXEC_SETID, [tid, uid, gid, 0]) if caller == super::SERVER => {
                self.credential_reply_owner(tid).map(|owner| {
                    let task = &self.tasks[owner];
                    let maps = &self.user_namespaces[task.user_namespace as usize].maps;
                    u32::from(!task.no_new_privs && maps[0].local(uid).is_some() && maps[1].local(gid).is_some())
                }).ok_or(3)
            }
            (ctl::CALLER_FILE_CAPS, [tid, uid, gid, real]) if caller == super::SERVER && real <= 1 =>
                self.credential_reply_owner(tid).map(|owner| self.file_caps(owner, uid, gid, real != 0)).ok_or(3),
            (ctl::CALLER_GLOBAL_CAPABLE, [tid, bit, 0, 0]) if caller == super::SERVER && bit < 64 =>
                self.credential_reply_owner(tid)
                    .map(|owner| u32::from(self.tasks[owner].capable(bit))).ok_or(3),
            (ctl::CALLER_NO_NEW_PRIVS, [tid, 0, 0, 0]) if caller == super::SERVER => self
                .reply_owner[caller]
                .filter(|&owner| self.tasks[owner].pid == tid)
                .map(|owner| u32::from(self.tasks[owner].no_new_privs))
                .ok_or(3),
            _ => Err(22),
        };
        match result {
            Ok(value) => self.tasks[caller].frame.complete(0, 0, [value, 0, 0, 0]),
            Err(error) => self.tasks[caller].error(error),
        }
    }

    pub(super) fn capability_call(
        &mut self,
        caller: usize,
        op: u32,
        header: u32,
        data: u32,
        transfer: &mut impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let result = (|| {
            let root = self.tasks[caller].frame.root;
            let mut raw = [0; 8];
            transfer(BufferOperation::ReadUser {
                root,
                address: header,
                output: &mut raw,
            })?;
            let version = u32::from_le_bytes(raw[..4].try_into().unwrap());
            let words = match version {
                abi::VERSION_1 => 1,
                abi::VERSION_2 | abi::VERSION_3 => 2,
                _ => {
                    transfer(BufferOperation::WriteUser {
                        root,
                        address: header,
                        bytes: &abi::VERSION_3.to_le_bytes(),
                    })?;
                    return if op == abi::GET && data == 0 {
                        Ok(())
                    } else {
                        Err(22)
                    };
                }
            };
            let tid = i32::from_le_bytes(raw[4..].try_into().unwrap());
            if tid < 0 {
                return Err(22);
            }
            if op == abi::SET && tid != 0 && tid as u32 != self.visible_tid(caller, caller) {
                return Err(1);
            }
            let target = if tid == 0 {
                caller
            } else {
                self.resolve_tid(caller, tid as u32)
                    .ok_or(3u32)?
            };
            if data == 0 && op == abi::GET {
                return Ok(());
            }
            let mut wire = [0; 24];
            let bytes = &mut wire[..12 * words];
            let old = self.tasks[target].sets();
            if op == abi::GET {
                for (i, row) in bytes.chunks_exact_mut(12).enumerate() {
                    for (dst, bits) in
                        row.chunks_exact_mut(4)
                            .zip([old.effective, old.permitted, old.inheritable])
                    {
                        dst.copy_from_slice(&((bits >> (32 * i)) as u32).to_le_bytes());
                    }
                }
                transfer(BufferOperation::WriteUser {
                    root,
                    address: data,
                    bytes,
                })
            } else {
                transfer(BufferOperation::ReadUser {
                    root,
                    address: data,
                    output: bytes,
                })?;
                let mut sets = [0u64; 3];
                for (i, row) in bytes.chunks_exact(12).enumerate() {
                    for (set, word) in sets.iter_mut().zip(row.chunks_exact(4)) {
                        *set |= u64::from(u32::from_le_bytes(word.try_into().unwrap())) << (32 * i);
                    }
                }
                let [effective, permitted, inheritable] = sets;
                let next = Sets {
                    effective,
                    permitted,
                    inheritable,
                };
                if !old.permits_change(next) {
                    return Err(1);
                }
                self.tasks[caller].capabilities = Some(next);
                Ok(())
            }
        })();
        match result {
            Ok(()) => self.tasks[caller].frame.complete(0, 0, [0; 4]),
            Err(error) => self.tasks[caller].error(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dropping_the_permitted_bit_is_irreversible_with_capset() {
        let root = Sets::from_ids(UserIds::ROOT);
        let dropped = Sets {
            permitted: root.permitted & !(1 << abi::SYS_TIME),
            effective: 0,
            ..root
        };
        assert!(root.permits_change(dropped));
        assert!(!dropped.permits_change(root));
        assert!(!dropped.permits_change(Sets {
            effective: 1 << abi::SYS_TIME,
            ..dropped
        }));
        assert!(dropped.permits_change(Sets {
            effective: 1 << abi::SYS_ADMIN,
            ..dropped
        }));
    }
}
