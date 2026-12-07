//! Process identity and POSIX mode-bit decisions, independent of IPC.
use dcpu32_os_abi::capability as cap;
use crate::{
    stat::{S_IFDIR, S_IFMT, S_IFREG, S_ISGID, S_ISUID, S_ISVTX},
    EACCES, EINVAL, EPERM, NGROUPS_MAX,
};

pub(crate) const EXECUTE: u32 = 1;
pub(crate) const WRITE: u32 = 2;
pub(crate) const READ: u32 = 4;

#[derive(Clone, Copy, Debug)]
pub struct FileAccess {
    pub(crate) mode: u32,
    pub(crate) uid: u32,
    pub(crate) gid: u32,
}

impl FileAccess {
    pub(crate) const fn root(mode: u32) -> Self {
        Self { mode, uid: 0, gid: 0 }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Identity {
    pub(crate) real: u32,
    pub(crate) effective: u32,
    saved: u32,
}

impl Identity {
    const ROOT: Self = Self { real: 0, effective: 0, saved: 0 };

    pub(crate) fn values(self) -> [u32; 3] {
        [self.real, self.effective, self.saved]
    }

    fn set_all(&mut self, requested: [u32; 3], privileged: bool) -> Result<(), u32> {
        let current = self.values();
        if !privileged && requested.iter().any(|id| *id != u32::MAX && !current.contains(id)) {
            return Err(EPERM);
        }
        let [real, effective, saved] = core::array::from_fn(|index| {
            if requested[index] == u32::MAX { current[index] } else { requested[index] }
        });
        *self = Self { real, effective, saved };
        Ok(())
    }

    fn set_pair(&mut self, real: u32, effective: u32, alternate_real: u32, privileged: bool) -> Result<(), u32> {
        if !privileged && real != u32::MAX && real != self.real && real != alternate_real {
            return Err(EPERM);
        }
        // An explicitly supplied real ID replaces the saved ID even if unchanged.
        let saved = if real != u32::MAX || (effective != u32::MAX && effective != self.real) {
            if effective == u32::MAX { self.effective } else { effective }
        } else {
            u32::MAX
        };
        self.set_all([real, effective, saved], privileged)
    }

    fn set(&mut self, id: u32, effective_only: bool, privileged: bool) -> Result<(), u32> {
        if id == u32::MAX {
            return Err(EINVAL);
        }
        if !privileged && id != self.real && id != self.saved {
            return Err(EPERM);
        }
        self.effective = id;
        if privileged && !effective_only {
            self.real = id;
            self.saved = id;
        }
        Ok(())
    }
}

pub(crate) type FileCaps = fn(u32, u32, u32, bool) -> u32;

#[derive(Clone, Copy)]
pub(crate) struct Credentials {
    pub(crate) user: Identity,
    pub(crate) group: Identity,
    pub(crate) mask: u32,
    pub(crate) private_user_namespace: bool,
    pub(crate) file_authority: Option<(u32, FileCaps)>,
    groups: [u32; NGROUPS_MAX],
    group_count: usize,
    startup_ids_match: bool,
}

impl Credentials {
    pub(crate) const BOOT: Self = Self {
        user: Identity::ROOT, group: Identity::ROOT, mask: 0,
        private_user_namespace: false, file_authority: None, groups: [0; NGROUPS_MAX], group_count: 0, startup_ids_match: true,
    };

    pub(crate) fn ids(&self) -> dcpu32_os_abi::process::CredentialIds {
        dcpu32_os_abi::process::CredentialIds {
            user: self.user.values(),
            group: self.group.values(),
        }
    }

    pub(crate) fn privileged(&self) -> bool {
        self.user.effective == 0 && !self.private_user_namespace
    }

    pub(crate) fn set_user(&mut self, id: u32, effective_only: bool, privileged: bool) -> Result<(), u32> {
        self.user.set(id, effective_only, privileged)
    }

    pub(crate) fn set_group(&mut self, id: u32, effective_only: bool, privileged: bool) -> Result<(), u32> {
        self.group.set(id, effective_only, privileged)
    }

    pub(crate) fn set_user_ids(&mut self, ids: [u32; 3], privileged: bool) -> Result<(), u32> {
        self.user.set_all(ids, privileged)
    }

    pub(crate) fn set_group_ids(&mut self, ids: [u32; 3], privileged: bool) -> Result<(), u32> {
        self.group.set_all(ids, privileged)
    }

    pub(crate) fn set_user_pair(&mut self, real: u32, effective: u32, privileged: bool) -> Result<(), u32> {
        self.user.set_pair(real, effective, self.user.effective, privileged)
    }

    pub(crate) fn set_group_pair(&mut self, real: u32, effective: u32, privileged: bool) -> Result<(), u32> {
        self.group.set_pair(real, effective, self.group.saved, privileged)
    }

    pub(crate) fn after_exec(&mut self, file: FileAccess) {
        if file.mode & S_IFMT == S_IFREG {
            if file.mode & S_ISUID != 0 {
                self.user.effective = file.uid;
            }
            if file.mode & (S_ISGID | 0o010) == (S_ISGID | 0o010) {
                self.group.effective = file.gid;
            }
        }
        self.user.saved = self.user.effective;
        self.group.saved = self.group.effective;
        self.startup_ids_match = self.user.real == self.user.effective
            && self.group.real == self.group.effective;
    }

    pub(crate) fn startup_ids_match(&self) -> bool {
        self.startup_ids_match
    }

    pub(crate) fn supplementary_groups(&self) -> &[u32] {
        &self.groups[..self.group_count]
    }

    pub(crate) fn set_groups(&mut self, groups: &[u32]) -> Result<(), u32> {
        if groups.len() > NGROUPS_MAX || groups.contains(&u32::MAX) {
            return Err(EINVAL);
        }
        self.groups[..groups.len()].copy_from_slice(groups);
        self.group_count = groups.len();
        Ok(())
    }

    pub(crate) fn effective(&self) -> AccessSubject<'_> {
        AccessSubject { uid: self.user.effective, gid: self.group.effective, groups: self.supplementary_groups(), authority: self.file_authority, real: false }
    }

    pub(crate) fn real(&self) -> AccessSubject<'_> {
        AccessSubject { uid: self.user.real, gid: self.group.real, groups: self.supplementary_groups(), authority: self.file_authority, real: true }
    }

    pub(crate) fn permits_entry_change(&self, parent: FileAccess, entry: Option<FileAccess>) -> Result<(), u32> {
        self.effective().permits_entry_change(parent, entry)
    }

    pub(crate) fn ownership(&self, file: FileAccess, uid: u32, gid: u32) -> Result<(u32, u32), u32> {
        self.effective().ownership(file, uid, gid)
    }

    pub(crate) fn change_mode(&self, file: FileAccess, mode: u32) -> Result<u32, u32> {
        self.effective().change_mode(file, mode)
    }

    pub(crate) fn creation_access(&self, mode: u32, directory: bool, parent: FileAccess) -> FileAccess {
        let inherit_group = parent.mode & S_ISGID != 0;
        let allowed = if directory { 0o1777 } else { 0o777 };
        let mut permissions = mode & allowed & !self.mask;
        if directory && (inherit_group || mode & S_ISGID != 0) {
            permissions |= S_ISGID;
        }
        FileAccess {
            mode: permissions,
            uid: self.user.effective,
            gid: if inherit_group { parent.gid } else { self.group.effective },
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct AccessSubject<'a> {
    uid: u32,
    gid: u32,
    groups: &'a [u32],
    authority: Option<(u32, FileCaps)>,
    real: bool,
}

impl AccessSubject<'_> {
    pub(crate) const fn new(uid: u32, gid: u32, groups: &[u32]) -> AccessSubject<'_> {
        AccessSubject { uid, gid, groups, authority: None, real: false }
    }

    pub(crate) fn privileged(self) -> bool {
        self.authority.is_none() && self.uid == 0
    }

    fn capable(self, file: FileAccess, bit: u32) -> bool {
        self.file_caps(file) & (1 << bit) != 0
    }

    fn file_caps(self, file: FileAccess) -> u32 {
        match self.authority {
            Some((tid, check)) => check(tid, file.uid, file.gid, self.real),
            None if self.uid == 0 => cap::FILE_CAPS,
            None => 0,
        }
    }

    pub(crate) fn owns(self, file: FileAccess) -> bool {
        self.uid == file.uid || self.capable(file, cap::FOWNER)
    }

    pub(crate) fn ownership(self, file: FileAccess, uid: u32, gid: u32) -> Result<(u32, u32), u32> {
        let new_uid = if uid == u32::MAX { file.uid } else { uid };
        let new_gid = if gid == u32::MAX { file.gid } else { gid };
        if (self.uid != file.uid || new_uid != file.uid
            || (gid != u32::MAX && gid != file.gid && !self.in_group(gid))) && !self.capable(file, cap::CHOWN)
        {
            return Err(EPERM);
        }
        Ok((new_uid, new_gid))
    }

    pub(crate) fn change_mode(self, file: FileAccess, mode: u32) -> Result<u32, u32> {
        if !self.owns(file) {
            return Err(EPERM);
        }
        let allowed = if file.mode & S_IFMT == S_IFDIR { 0o3777 } else { 0o6777 };
        let mut mode = mode & allowed;
        if mode & S_ISGID != 0 && !self.in_group(file.gid) && !self.capable(file, cap::FSETID) {
            mode &= !S_ISGID;
        }
        Ok(mode)
    }

    pub(crate) fn change_times(self, file: FileAccess, times: [crate::stat::TimeUpdate; 2]) -> Result<(), u32> {
        use crate::stat::TimeUpdate::{Now, Omit};
        if times == [Omit; 2] || self.owns(file) {
            Ok(())
        } else if times == [Now; 2] {
            self.permits(file, WRITE)
        } else {
            Err(EPERM)
        }
    }

    pub(crate) fn permits_entry_change(self, parent: FileAccess, entry: Option<FileAccess>) -> Result<(), u32> {
        self.permits(parent, WRITE)?;
        if parent.mode & S_ISVTX != 0 && !self.owns(parent) && entry.is_some_and(|file| !self.owns(file))
        {
            return Err(EPERM);
        }
        Ok(())
    }

    pub(crate) fn in_group(self, gid: u32) -> bool {
        self.gid == gid || self.groups.contains(&gid)
    }

    pub(crate) fn permits(self, file: FileAccess, rights: u32) -> Result<(), u32> {
        let shift = if self.uid == file.uid { 6 } else if self.in_group(file.gid) { 3 } else { 0 };
        if (file.mode >> shift) & rights == rights {
            return Ok(());
        }
        let caps = self.file_caps(file);
        let directory = file.mode & S_IFMT == S_IFDIR;
        if caps & (1 << cap::DAC_READ_SEARCH) != 0
            && (rights == READ || (directory && rights & WRITE == 0)) {
            return Ok(());
        }
        if (rights & EXECUTE == 0 || directory || file.mode & 0o111 != 0)
            && caps & (1 << cap::DAC_OVERRIDE) != 0 {
            return Ok(());
        }
        Err(EACCES)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stat::S_IFREG;

    #[test]
    fn mode_bits_choose_one_class_and_root_still_needs_an_execute_bit() {
        let mut credentials = Credentials::BOOT;
        let file = FileAccess { mode: S_IFREG | 0o046, uid: 12, gid: 34 };
        assert_eq!(credentials.effective().permits(file, EXECUTE), Err(EACCES));
        assert_eq!(credentials.effective().permits(FileAccess::root(S_IFDIR), EXECUTE), Ok(()));
        credentials.set_group(34, false, credentials.privileged()).unwrap();
        credentials.set_user(12, false, credentials.privileged()).unwrap();
        assert_eq!(credentials.effective().permits(file, READ), Err(EACCES));
        assert_eq!(credentials.effective().permits(FileAccess { uid: 56, ..file }, READ), Ok(()));
        assert_eq!(credentials.effective().permits(FileAccess { uid: 56, ..file }, WRITE), Err(EACCES));
        assert_eq!(credentials.effective().permits(FileAccess { uid: 56, gid: 78, ..file }, WRITE), Ok(()));
    }

    #[test]
    fn real_and_effective_group_views_share_supplementary_membership() {
        let mut credentials = Credentials::BOOT;
        credentials.set_group(12, false, credentials.privileged()).unwrap();
        credentials.set_group(34, true, credentials.privileged()).unwrap();
        credentials.set_groups(&[45]).unwrap();
        credentials.set_user(56, false, credentials.privileged()).unwrap();
        let file = FileAccess { mode: S_IFREG | 0o040, uid: 1, gid: 12 };
        assert_eq!(credentials.real().permits(file, READ), Ok(()));
        assert_eq!(credentials.effective().permits(file, READ), Err(EACCES));
        let file = FileAccess { gid: 34, ..file };
        assert_eq!(credentials.real().permits(file, READ), Err(EACCES));
        assert_eq!(credentials.effective().permits(file, READ), Ok(()));
        let file = FileAccess { gid: 45, ..file };
        assert_eq!(credentials.real().permits(file, READ), Ok(()));
        assert_eq!(credentials.effective().permits(file, READ), Ok(()));
    }

    #[test]
    fn set_id_modes_select_each_effective_id_and_save_the_result() {
        let mut credentials = Credentials::BOOT;
        credentials.set_group(12, false, credentials.privileged()).unwrap();
        credentials.set_user(13, false, credentials.privileged()).unwrap();
        let executable = FileAccess { mode: S_IFREG | S_ISUID | 0o755, uid: 31, gid: 32 };
        credentials.after_exec(executable);
        assert_eq!((credentials.user.effective, credentials.group.effective), (31, 12));
        credentials.set_user(13, true, credentials.privileged()).unwrap();
        credentials.set_user(31, true, credentials.privileged()).unwrap();
        credentials.after_exec(FileAccess { mode: S_IFREG | S_ISGID | 0o755, ..executable });
        assert_eq!((credentials.user.effective, credentials.group.effective), (31, 32));
        assert_eq!((credentials.user.real, credentials.group.real), (13, 12));
        credentials.set_group(12, true, credentials.privileged()).unwrap();
        credentials.set_group(32, true, credentials.privileged()).unwrap();
    }

    #[test]
    fn startup_ids_record_both_id_pairs_until_the_next_exec() {
        let executable = FileAccess { mode: S_IFREG | 0o755, uid: 31, gid: 32 };
        for (mode, expected) in [(0, true), (S_ISUID, false), (S_ISGID, false)] {
            let mut credentials = Credentials::BOOT;
            credentials.set_group(12, false, credentials.privileged()).unwrap();
            credentials.set_user(13, false, credentials.privileged()).unwrap();
            credentials.after_exec(FileAccess { mode: executable.mode | mode, ..executable });
            assert_eq!(credentials.startup_ids_match(), expected);
            credentials.set_user(13, true, credentials.privileged()).unwrap();
            credentials.set_group(12, true, credentials.privileged()).unwrap();
            assert_eq!(credentials.startup_ids_match(), expected);
            let mut child = credentials;
            child.after_exec(executable);
            assert!(child.startup_ids_match());
            assert_eq!(credentials.startup_ids_match(), expected);
        }

        let mut credentials = Credentials::BOOT;
        credentials.set_group(42, true, credentials.privileged()).unwrap();
        assert!(credentials.startup_ids_match());
        credentials.after_exec(executable);
        assert!(!credentials.startup_ids_match());
    }
}
