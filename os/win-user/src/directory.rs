use crate::{
    listbox::ListItem, ClassHandle, Error, Name, User, WindowHandle, MAX_LIST_ITEMS,
    MAX_TITLE_BYTES,
};

pub const DDL_READONLY: u32 = 0x01;
pub const DDL_HIDDEN: u32 = 0x02;
pub const DDL_DIRECTORY: u32 = 0x10;
pub const DDL_EXCLUSIVE: u32 = 0x8000;
const ATTRIBUTES: u32 = DDL_READONLY | DDL_HIDDEN | DDL_DIRECTORY;
const FLAGS: u32 = ATTRIBUTES | DDL_EXCLUSIVE;
const ALL_FILES: &[u8] = b"*.*";

pub struct DirectoryEntry<'a> {
    pub name: &'a [u8],
    pub attributes: u32,
}

/// The filesystem port for an open directory. Errors are POSIX errno values.
pub trait Directory {
    fn next_entry(&mut self) -> Result<Option<DirectoryEntry<'_>>, u32>;
    /// Change the current directory using this handle. When requested, write
    /// the absolute path into caption and return its length excluding NUL.
    fn enter(&mut self, caption: Option<&mut [u8]>) -> Result<usize, u32>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectoryError {
    User(Error),
    Filesystem(u32),
}

impl From<Error> for DirectoryError {
    fn from(error: Error) -> Self {
        Self::User(error)
    }
}

impl User {
    /// Typed LB_DIR. Append entries from the supplied directory starting at its current position.
    #[inline(never)]
    pub fn listbox_directory(
        &mut self,
        list: WindowHandle,
        pattern: &[u8],
        flags: u32,
        directory: &mut impl Directory,
    ) -> Result<u32, DirectoryError> {
        check_flags(flags)?;
        if pattern.is_empty() || pattern.iter().any(|&c| c == 0 || c == b'/') {
            return Err(Error::InvalidParameter.into());
        }
        let free = MAX_LIST_ITEMS - self.listbox_len(list)?;
        let mut items = [ListItem::EMPTY; MAX_LIST_ITEMS];
        let count = collect(directory, pattern, flags, false, &mut items[..free])?;
        for item in &items[..count] {
            self.add_listbox_item(list, *item)?;
        }
        Ok(count as u32)
    }

    /// POSIX DlgDirList. The NUL-terminated search buffer receives the leaf pattern.
    /// Zero control IDs omit the respective list or path caption.
    #[inline(never)]
    pub fn dlg_dir_list<D: Directory>(
        &mut self,
        dialog: WindowHandle,
        search: &mut [u8],
        list_id: u32,
        caption_id: u32,
        flags: u32,
        open_directory: impl FnOnce(&[u8]) -> Result<D, u32>,
    ) -> Result<(), DirectoryError> {
        check_flags(flags)?;
        self.window(dialog)?;
        let list = if list_id == 0 {
            None
        } else {
            let list = self
                .get_dlg_item(dialog, list_id)?
                .ok_or(Error::InvalidWindow)?;
            self.listbox_len(list)?;
            Some(list)
        };
        let caption = if caption_id == 0 {
            None
        } else {
            let caption = self
                .get_dlg_item(dialog, caption_id)?
                .ok_or(Error::InvalidWindow)?;
            if self.window(caption)?.class != Some(ClassHandle::STATIC) {
                return Err(Error::InvalidClass.into());
            }
            Some(caption)
        };
        let end = search
            .iter()
            .position(|&c| c == 0)
            .ok_or(Error::InvalidParameter)?;
        let input = &search[..end];
        let (path, leaf) = match input.iter().rposition(|&c| c == b'/') {
            Some(at) => (&input[..at.max(1)], &input[at + 1..]),
            None => (b".".as_slice(), input),
        };
        if path.iter().any(|&c| matches!(c, b'*' | b'?')) {
            return Err(Error::InvalidParameter.into());
        }
        let pattern = if leaf.is_empty() { ALL_FILES } else { leaf };
        let pattern_len = pattern.len();
        if pattern_len >= search.len() {
            return Err(Error::InvalidParameter.into());
        }

        let mut directory = open_directory(path).map_err(DirectoryError::Filesystem)?;
        let mut items = [ListItem::EMPTY; MAX_LIST_ITEMS];
        let count = if list.is_some() {
            collect(&mut directory, pattern, flags, true, &mut items)?
        } else {
            0
        };
        let mut current = [0; MAX_TITLE_BYTES + 1];
        let len = directory
            .enter(caption.map(|_| current.as_mut_slice()))
            .map_err(DirectoryError::Filesystem)?;
        if let Some(caption) = caption {
            let path = current.get(..len).ok_or(Error::InvalidParameter)?;
            self.set_window_text(caption, path)?;
        }
        if let Some(list) = list {
            self.reset_listbox(list)?;
            for item in &items[..count] {
                self.add_listbox_item(list, *item)?;
            }
        }
        if leaf.is_empty() {
            search[..pattern_len].copy_from_slice(ALL_FILES);
        } else {
            search.copy_within(end - pattern_len..end, 0);
        }
        search[pattern_len] = 0;
        Ok(())
    }

    /// Copies the selected path component, ending directories with a POSIX slash.
    /// None means no selection. Some(true) means that the selection is a directory.
    pub fn dlg_dir_select(
        &self,
        dialog: WindowHandle,
        list_id: u32,
        output: &mut [u8],
    ) -> Result<Option<bool>, Error> {
        let list = self
            .get_dlg_item(dialog, list_id)?
            .ok_or(Error::InvalidWindow)?;
        let Some(item) = self.current_listbox_item(list)? else {
            return Ok(None);
        };
        let mut text = item.text;
        if item.directory {
            text.bytes[text.len - 1] = b'/';
        }
        let path = &text.as_bytes()[usize::from(item.directory)..];
        if output.len() <= path.len() {
            return Err(Error::InvalidParameter);
        }
        crate::resources::copy_c_string(path, output);
        Ok(Some(item.directory))
    }
}

fn check_flags(flags: u32) -> Result<(), Error> {
    if flags & !FLAGS != 0 {
        return Err(Error::Unsupported);
    }
    Ok(())
}

fn collect(
    directory: &mut impl Directory,
    pattern: &[u8],
    flags: u32,
    dialog: bool,
    output: &mut [ListItem],
) -> Result<usize, DirectoryError> {
    let mut count = 0;
    let mut files = 0;
    while let Some(entry) = directory.next_entry().map_err(DirectoryError::Filesystem)? {
        if entry.name.is_empty() || entry.name.contains(&b'/') {
            return Err(Error::InvalidParameter.into());
        }
        if entry.name == b"." {
            continue;
        }
        let is_dir = entry.attributes & DDL_DIRECTORY != 0;
        let attributes = entry.attributes & ATTRIBUTES;
        let requested = flags & ATTRIBUTES;
        let exclusive = flags & DDL_EXCLUSIVE != 0;
        if attributes & !requested != 0
            || (exclusive && attributes == 0)
            || (!(dialog && is_dir) && !matches(pattern, entry.name))
        {
            continue;
        }
        let size = entry.name.len() + if is_dir { 2 } else { 0 };
        if size > MAX_TITLE_BYTES {
            return Err(Error::Capacity.into());
        }
        let mut text = Name::new(entry.name)?;
        if is_dir {
            text.bytes.copy_within(..text.len, 1);
            text.bytes[0] = b'[';
            text.bytes[size - 1] = b']';
            text.len = size;
        }
        if count == output.len() {
            return Err(Error::Capacity.into());
        }
        let index = if dialog && !is_dir {
            output.copy_within(files..count, files + 1);
            files += 1;
            files - 1
        } else {
            count
        };
        output[index] = ListItem {
            text,
            directory: is_dir,
        };
        count += 1;
    }
    Ok(count)
}

fn matches(pattern: &[u8], name: &[u8]) -> bool {
    let pattern = if name.contains(&b'.') {
        pattern
    } else {
        pattern.strip_suffix(b".*").unwrap_or(pattern)
    };
    let (mut p, mut n) = (0, 0);
    let mut retry = None;
    while n < name.len() {
        match pattern.get(p) {
            Some(b'*') => {
                p += 1;
                retry = Some((p, n));
            }
            Some(&c) if c == b'?' || c.eq_ignore_ascii_case(&name[n]) => {
                p += 1;
                n += 1;
            }
            _ => match retry {
                Some((after_star, used)) => {
                    p = after_star;
                    n = used + 1;
                    retry = Some((p, n));
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|&c| c == b'*')
}
