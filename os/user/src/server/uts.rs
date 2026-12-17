//! UTS names are shared independently of address spaces and descriptor tables.
use super::*;

#[derive(Clone, Copy, Default)]
struct Member {
    tid: u32,
    process: u32,
    group: usize,
    network: usize,
}

// All possible live memberships plus one namespace pin per open description.
const NAMESPACES: usize = 2 + MAX_TASKS * (1 + crate::descriptors::OPEN_MAX);
const NET_DEVICE: u32 = u32::MAX - 3;
const NS_DEVICE: u32 = u32::MAX - 1;

pub(super) struct UtsNamespaces {
    scratch: [u8; 64],
    live_networks: u32,
    checked_epoch: Option<u32>,
    members: [Member; MAX_TASKS],
    // Slot zero also belongs to boot tasks that have not contacted the service.
    names: [[u8; 64]; NAMESPACES],
}

impl UtsNamespaces {
    pub(super) const fn new() -> Self {
        let mut names = [[0; 64]; NAMESPACES];
        let initial = dcpu32_os_abi::utsname::DEFAULT_HOSTNAME;
        let mut i = 0;
        while i < initial.len() {
            names[0][i] = initial[i];
            i += 1;
        }
        Self {
            scratch: [0; 64],
            live_networks: 0,
            checked_epoch: None,
            members: [Member {
                tid: 0,
                process: 0,
                group: 0,
                network: 0,
            }; MAX_TASKS],
            names,
        }
    }
    fn group(&self, tid: u32) -> usize {
        let m = self.members[task_slot(tid).unwrap()];
        if m.tid == tid {
            m.group
        } else {
            0
        }
    }
    pub(super) fn network(&self, tid: u32) -> usize {
        task_slot(tid).and_then(|i| self.members.get(i)).filter(|m| m.tid == tid).map_or(0, |m| m.network)
    }
    fn assign_network(&mut self, tid: u32, pid: u32, group: usize) {
        self.checked_epoch = None;
        self.assign(tid, pid, self.group(tid));
        self.members[task_slot(tid).unwrap()].network = group;
    }
    pub(super) fn stat(&self, stat: Stat, mounts: &crate::pathname::mounts::MountNamespaces) -> Stat {
        if let Some(pid) = crate::ninep::proc_net_owner(stat, false) {
            return Stat::device(NET_DEVICE, self.network(pid) as u64, crate::stat::S_IFREG | 0o444);
        }
        if let Some(pid) = crate::ninep::proc_mount_owner(stat, false) {
            return Stat::device(crate::pathname::mounts::MOUNT_DEVICE, mounts.group(pid) as u64, crate::stat::S_IFREG | 0o444);
        }
        crate::ninep::proc_uts_owner(stat, false).map_or(stat, |pid| {
            Stat::device(
                NS_DEVICE,
                self.group(pid) as u64,
                crate::stat::S_IFREG | 0o444,
            )
        })
    }
    pub(super) fn readlink(&self, stat: Stat, mounts: &crate::pathname::mounts::MountNamespaces, out: &mut [u8]) -> Option<usize> {
        let (prefix, mut n) = if let Some(owner) = crate::ninep::proc_net_owner(stat, true) {
            (b"net:[", self.network(owner))
        } else if let Some(owner) = crate::ninep::proc_mount_owner(stat, true) {
            (b"mnt:[", mounts.group(owner))
        } else {
            (b"uts:[", self.group(crate::ninep::proc_uts_owner(stat, true)?))
        };
        let mut token = [0; 24];
        let mut i = token.len() - 1;
        token[i] = b']';
        loop {
            i -= 1;
            token[i] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        i -= 5;
        token[i..i + 5].copy_from_slice(prefix);
        let len = out.len().min(token.len() - i);
        out[..len].copy_from_slice(&token[i..i + len]);
        Some(len)
    }
    fn assign(&mut self, tid: u32, process: u32, group: usize) {
        self.members[task_slot(tid).unwrap()] = Member {
            tid,
            process,
            group,
            network: self.network(tid),
        };
    }
    pub(super) fn inherit(&mut self, parent: u32, child: u32, process: u32) {
        self.assign(child, process, self.group(parent));
        self.assign_network(child, process, self.network(parent));
    }
    pub(super) fn reset(&mut self, process: u32, keep_leader: bool) {
        self.checked_epoch = None;
        for m in &mut self.members {
            if m.process == process && !(keep_leader && m.tid == process) {
                *m = Member::default();
            }
        }
    }
    pub(super) fn exit(&mut self, tid: u32) {
        self.checked_epoch = None;
        if let Some(slot) = task_slot(tid) {
            if self.members[slot].tid == tid {
                self.members[slot] = Member::default();
            }
        }
    }
    pub(super) fn unshare(&mut self, tid: u32, process: u32, files: &OpenFiles) {
        let previous = self.group(tid);
        let mut pinned = [false; NAMESPACES];
        files.mark_inode_slots(NS_DEVICE, &mut pinned);
        let next = (1..self.names.len())
            .find(|&n| {
                n != previous
                    && !pinned[n]
                    && !self
                        .members
                        .iter()
                        .any(|m| m.tid != 0 && m.tid != tid && m.group == n)
            })
            .expect("capacity includes every other task and open description");
        self.names[next] = self.names[previous];
        self.assign(tid, process, next);
    }
}

impl<D: BlockDevice> Server<'_, D> {
    pub(super) fn free_network_group(&self) -> Result<usize, u32> {
        (1..dcpu32_os_abi::NETWORK_NAMESPACES)
            .find(|&n| self.uts.live_networks & (1 << n) == 0).ok_or(crate::ENOSPC)
    }

    pub(super) fn release_unused_networks(&mut self) {
        let epoch = self.files.release_epoch;
        let closed = core::mem::take(&mut self.fs.closed_network_file);
        if self.uts.live_networks == 0 || (!closed && self.uts.checked_epoch == Some(epoch)) { return; }
        self.uts.checked_epoch = Some(epoch);
        let mut candidates = self.uts.live_networks;
        for member in &self.uts.members { candidates &= !(1 << member.network); }
        if candidates == 0 { return; }
        let mut pinned = [false; dcpu32_os_abi::NETWORK_NAMESPACES];
        self.files.mark_inode_slots(NET_DEVICE, &mut pinned);
        while candidates != 0 {
            let group = candidates.trailing_zeros() as usize;
            candidates &= candidates - 1;
            if pinned[group] || self.files.pins_network(group)
                || self.fs.networks[group].as_ref().is_some_and(|port| port.has_open_files())
                || self.network.as_ref().is_some_and(|port| port.namespace_in_use(group))
            { continue; }
            self.uts.live_networks &= !(1 << group);
            if let Some(port) = &mut self.network { port.release_namespace(group); }
        }
    }

    pub(super) fn start_network_group(&mut self, tid: u32, pid: u32, group: usize) {
        self.uts.live_networks |= 1 << group;
        if let Some(network) = &mut self.network { network.reset_namespace(group); }
        if let Some(port) = &mut self.fs.networks[group] { port.reset_connection(); }
        self.uts.assign_network(tid, pid, group);
    }
    pub(super) fn prepare_sysname(
        &mut self,
        tid: u32,
        pid: u32,
        request: Message,
    ) -> Result<Option<usize>, u32> {
        let op = request[0] & 0xffff;
        let write = match op {
            WRITE | WRITE_VECTOR | WRITE_FILE_BUFFER => true,
            READ | READ_VECTOR | READ_BUFFER => false,
            _ => return Ok(None),
        };
        let slot = task_slot(pid).ok_or(EINVAL)?;
        let Ok(OpenFile::Filesystem(index)) = self.processes[slot].descriptors.get(request[1])
        else {
            return Ok(None);
        };
        if self.files.file_ref(index).node.connected_device()
            != Some(crate::filesystem::SYSNAME_RDEV)
        {
            return Ok(None);
        }
        if write && !self.may_administer_uts(tid, slot) {
            return Err(EPERM);
        }
        let group = self.uts.group(tid);
        self.uts.scratch = self.uts.names[group];
        #[cfg(target_arch = "dcpu32")]
        {
            let reply = crate::transport::invoke(
                dcpu32_os_abi::PUBLISH_REQUEST_SLICE,
                tid,
                [
                    self.uts.scratch.as_mut_ptr() as u32,
                    64,
                    u32::from(write),
                    0,
                ],
            );
            if reply.status != 0 {
                return Err(reply.words[0]);
            }
        }
        Ok(write.then_some(group))
    }
    pub(super) fn commit_sysname(&mut self, group: usize) {
        // The device filled the published scratch through a checked kernel copy.
        self.uts.names[group] = unsafe { core::ptr::read_volatile(&self.uts.scratch) };
    }
    pub(super) fn may_administer_uts(&self, tid: u32, slot: usize) -> bool {
        (self.capability_check)(
            tid,
            dcpu32_os_abi::capability::SYS_ADMIN,
            self.processes[slot].credentials.user.effective,
        )
    }

    pub(super) fn uts_request(
        &mut self,
        tid: u32,
        pid: u32,
        slot: usize,
        request: Message,
    ) -> Result<u32, u32> {
        use crate::linux_process::{CLONE_FILES, CLONE_FS, CLONE_NEWNET, CLONE_NEWNS, CLONE_NEWPID, CLONE_NEWUSER, CLONE_NEWUTS};
        let [op, arg, _, len] = request;
        let group = self.uts.group(tid);
        if op == UTS_UNAME {
            if len as usize != dcpu32_os_abi::utsname::Utsname::BYTES {
                return Err(EINVAL);
            }
            #[cfg(target_arch = "dcpu32")]
            let mut identity = crate::utsname::kernel_identity()?;
            #[cfg(all(target_arch = "aarch64", target_os = "none"))]
            let mut identity = dcpu32_os_abi::utsname::Utsname::new([b"DCPU-32", b"", env!("CARGO_PKG_VERSION").as_bytes(), b"TB128FU", b"aarch64"]);
            #[cfg(not(any(target_arch = "dcpu32", all(target_arch="aarch64", target_os="none"))))]
            let mut identity =
                dcpu32_os_abi::utsname::Utsname::new([b"DCPU-32", b"", b"", b"", b"dcpu32"]);
            identity.set_nodename(&self.uts.names[group]);
            (self.copy_caller)(tid, identity.as_bytes())?;
            return Ok(len);
        }
        if op == UTS_UNSHARE {
            if arg & !(CLONE_FILES | CLONE_FS | CLONE_NEWNET | CLONE_NEWNS | CLONE_NEWPID | CLONE_NEWUSER | CLONE_NEWUTS) != 0 {
                return Err(EINVAL);
            }
            let new_user = arg & CLONE_NEWUSER != 0;
            if !new_user && arg & (CLONE_NEWNET | CLONE_NEWNS | CLONE_NEWUTS) != 0 && !self.may_administer_uts(tid, slot) {
                return Err(EPERM);
            }
            let net = if arg & CLONE_NEWNET != 0 { Some(self.free_network_group()?) } else { None };
            let mount_group = if arg & CLONE_NEWNS != 0 { Some(self.fs.mounts.copy_group(tid, &self.files)?) } else { None };
            if new_user {
                (self.unshare_user_namespace)(tid, arg & CLONE_NEWPID != 0)?;
                self.processes[slot].credentials.private_user_namespace = true;
            } else if arg & CLONE_NEWPID != 0 {
                (self.select_pid_namespace)(tid, PidNamespaceSelection::New)?;
            }
            if let Some(mount_group) = mount_group {
                self.fs.mounts.assign(tid, pid, mount_group);
            }
            if let Some(group) = net { self.start_network_group(tid, pid, group); }
            if arg & CLONE_NEWUTS != 0 {
                self.uts.unshare(tid, pid, &self.files);
            }
            if arg & (CLONE_FS | CLONE_NEWNS | CLONE_NEWUSER) != 0 {
                self.unshare_fs(tid, pid);
            }
            if arg & CLONE_FILES != 0 {
                self.unshare_fds(tid, pid);
            }
            return Ok(0);
        }
        if op == UTS_SETNS {
            if let OpenFile::Filesystem(index) = self.processes[slot].descriptors.get(arg)? {
                if let Node::Remote(stat, Some(_)) = self.files.file_ref(index).node {
                    if let Some((kind, namespace)) = crate::ninep::proc_kernel_namespace(stat) {
                        if request[2] != 0 && request[2] != kind { return Err(EINVAL); }
                        if kind == CLONE_NEWUSER {
                            self.require_private_fs(tid, pid)?;
                            (self.join_user_namespace)(tid, UserNamespaceTarget::File(namespace))?;
                            self.processes[slot].credentials.private_user_namespace = true;
                        } else {
                            (self.select_pid_namespace)(tid, PidNamespaceSelection::File(namespace))?;
                        }
                        return Ok(0);
                    }
                }
            }
        }
        let kernel_authorizes = op == UTS_SETNS && request[2] != 0 && request[2] & !(CLONE_NEWPID | CLONE_NEWUSER) == 0;
        if !kernel_authorizes && !self.may_administer_uts(tid, slot) {
            return Err(EPERM);
        }
        match op {
            UTS_SETHOSTNAME => {
                if len > 64 {
                    return Err(EINVAL);
                }
                let mut bytes = [0; 64];
                if len != 0 {
                    (self.copy_input)(tid, &mut bytes[..len as usize])?;
                }
                self.uts.names[group] = bytes;
            }
            UTS_SETNS => {
                let handle = self.processes[slot].descriptors.get(arg)?;
                if let OpenFile::Filesystem(index) = handle {
                    if let Node::Remote(stat, None) = self.files.file_ref(index).node {
                        if stat.st_dev == crate::pathname::mounts::MOUNT_DEVICE {
                            if !matches!(request[2], 0 | CLONE_NEWNS) { return Err(EINVAL); }
                            self.require_private_fs(tid, pid)?;
                            self.fs.mounts.assign(tid, pid, stat.st_ino as usize);
                            return Ok(0);
                        }
                        if stat.st_dev == NET_DEVICE {
                            if !matches!(request[2], 0 | CLONE_NEWNET) { return Err(EINVAL); }
                            self.uts.assign_network(tid, pid, stat.st_ino as usize);
                            return Ok(0);
                        }
                        if stat.st_dev == NS_DEVICE {
                            if !matches!(request[2], 0 | CLONE_NEWUTS) {
                                return Err(EINVAL);
                            }
                            self.uts.assign(tid, pid, stat.st_ino as usize);
                            return Ok(0);
                        }
                    }
                }
                let flags = request[2];
                if flags == 0 || flags & !(CLONE_NEWUSER | CLONE_NEWPID | CLONE_NEWNET | CLONE_NEWUTS | CLONE_NEWNS) != 0 {
                    return Err(EINVAL);
                }
                let target = self.process_handle_pid(handle).ok_or(EINVAL)?;
                let owner = &self.processes[task_slot(target).ok_or(crate::ESRCH)?];
                if owner.pid != target || !owner.alive || crate::linux_process::pidfd_events(target)!=0 {
                    return Err(crate::ESRCH);
                }
                if flags & (CLONE_NEWUSER | CLONE_NEWNS) != 0 {
                    self.require_private_fs(tid, pid)?;
                }
                if flags & CLONE_NEWUSER != 0 {
                    (self.join_user_namespace)(tid, UserNamespaceTarget::Process {
                        endpoint: target, saved_gid: owner.credentials.group.values()[2],
                        include_pid: flags & CLONE_NEWPID != 0,
                    })?;
                    self.processes[slot].credentials.private_user_namespace = true;
                } else if flags & CLONE_NEWPID != 0 {
                    (self.select_pid_namespace)(tid, PidNamespaceSelection::Process { endpoint: target, saved_gid: owner.credentials.group.values()[2] })?;
                }
                if flags & CLONE_NEWNS != 0 {
                    self.fs.mounts.assign(tid, pid, self.fs.mounts.group(target));
                }
                if flags & CLONE_NEWNET != 0 { self.uts.assign_network(tid, pid, self.uts.network(target)); }
                if flags & CLONE_NEWUTS != 0 {
                    self.uts.assign(tid, pid, self.uts.group(target));
                }
            }
            _ => return Err(EINVAL),
        }
        Ok(0)
    }
}

impl<D: BlockDevice> Request<'_, '_, D> {
    pub(super) fn attach_uts(&mut self, fd: u32) {
        let Ok(OpenFile::Filesystem(index)) = self.descriptors.get(fd) else {
            return;
        };
        let description = self.files.file(index);
        let Node::Remote(stat, Some(handle)) = description.node else {
            return;
        };
        let replacement = self.uts.stat(stat, &self.fs.mounts);
        if replacement.st_dev != NET_DEVICE && replacement.st_dev != NS_DEVICE && replacement.st_dev != crate::pathname::mounts::MOUNT_DEVICE {
            return;
        }
        description.node = Node::Remote(replacement, None);
        self.fs.release_remote(handle);
    }
}
