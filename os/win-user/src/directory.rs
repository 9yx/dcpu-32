use dcpu32_gdi::{DcHandle, Gdi};

use crate::{
    listbox::ListItem, ClassHandle, CursorHandle, Error, Message, Name, User, WindowHandle,
    LBN_ERRSPACE, LB_RESETCONTENT, MAX_LIST_ITEMS, MAX_TITLE_BYTES,
};

pub const DDL_READONLY: u32 = 0x01;
pub const DDL_HIDDEN: u32 = 0x02;
pub const DDL_SYSTEM: u32 = 0x04;
pub const DDL_DIRECTORY: u32 = 0x10;
pub const DDL_ARCHIVE: u32 = 0x20;
pub const DDL_DRIVES: u32 = 0x4000;
pub const DDL_EXCLUSIVE: u32 = 0x8000;
const ATTRIBUTES: u32 = DDL_READONLY | DDL_HIDDEN | DDL_DIRECTORY;
const FLAGS: u32 = ATTRIBUTES | DDL_EXCLUSIVE;
const DOS_SEARCH_ATTRIBUTES: u32 = DDL_HIDDEN | DDL_SYSTEM | DDL_DIRECTORY;
const OEM_ATTRIBUTES: u32 = DOS_SEARCH_ATTRIBUTES | DDL_READONLY | DDL_ARCHIVE;
const OEM_FLAGS: u32 = OEM_ATTRIBUTES | DDL_EXCLUSIVE | DDL_DRIVES;
const ALL_FILES: &[u8] = b"*.*";

#[derive(Clone, Copy)]
enum DirectoryListing<'a> {
    Posix(&'a [u8]),
    Dialog(&'a [u8]),
    Oem([u8; 11]),
}

pub struct DirectoryEntry<'a> {
    pub name: &'a [u8],
    pub attributes: u32,
}

/// Cursor shape and presentation port for a directory operation on a display.
pub struct DirectoryWaitCursor<'a> {
    pub shape: CursorHandle,
    pub present: &'a mut dyn FnMut(&User, &Gdi<'_>) -> Result<(), Error>,
}

/// The filesystem port for an open directory. Errors are POSIX errno values.
pub trait Directory {
    fn next_entry(&mut self) -> Result<Option<DirectoryEntry<'_>>, u32>;
    /// Change the current directory using this handle. When requested, write
    /// the absolute path into caption and return its length excluding NUL.
    fn enter(&mut self, caption: Option<&mut [u8]>) -> Result<usize, u32>;
}

/// Restart enumeration on the same open directory.
pub trait RewindableDirectory: Directory {
    fn rewind(&mut self) -> Result<(), u32>;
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
        let count = collect(directory, flags, DirectoryListing::Posix(pattern), &mut items[..free])?;
        for item in &items[..count] {
            self.add_listbox_item(list, *item)?;
        }
        Ok(count as u32)
    }

    /// USER.515. Return the index of the last inserted item, or None if no item qualified.
    /// Bits 0 to 25 of dos_drives supply the enabled drive letters A through Z.
    pub fn listbox_directory_oem(
        &mut self,
        list: WindowHandle,
        pattern: &[u8],
        flags: u32,
        directory: &mut impl Directory,
        dos_drives: u32,
    ) -> Result<Option<u32>, DirectoryError> {
        self.listbox_directory_oem_with_display(list, pattern, flags, directory, dos_drives, None, None)
    }

    /// USER.515 with an acquired display DC for the final synchronous redraw.
    pub fn listbox_directory_oem_on_display(
        &mut self,
        list: WindowHandle,
        pattern: &[u8],
        flags: u32,
        directory: &mut impl Directory,
        dos_drives: u32,
        display: (&mut Gdi<'_>, DcHandle),
    ) -> Result<Option<u32>, DirectoryError> {
        self.listbox_directory_oem_with_display(list, pattern, flags, directory, dos_drives, Some(display), None)
    }

    /// USER.515 with a temporary cursor presented while reading the directory.
    pub fn listbox_directory_oem_with_wait_cursor(
        &mut self,
        list: WindowHandle,
        pattern: &[u8],
        flags: u32,
        directory: &mut impl Directory,
        dos_drives: u32,
        display: (&mut Gdi<'_>, DcHandle),
        wait: DirectoryWaitCursor<'_>,
    ) -> Result<Option<u32>, DirectoryError> {
        self.cursor_shape(wait.shape)?;
        self.listbox_directory_oem_with_display(list, pattern, flags, directory, dos_drives, Some(display), Some(wait))
    }

    fn listbox_directory_oem_with_display(
        &mut self,
        list: WindowHandle,
        pattern: &[u8],
        flags: u32,
        directory: &mut impl Directory,
        dos_drives: u32,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
        mut wait: Option<DirectoryWaitCursor<'_>>,
    ) -> Result<Option<u32>, DirectoryError> {
        if flags & !OEM_FLAGS != 0 {
            return Err(Error::Unsupported.into());
        }
        let mask = dos_name_fields(pattern, true).ok_or(Error::InvalidParameter)?;
        self.set_listbox_directory_redraw(list, false, None)?;
        let mut previous_cursor = None;
        let mut presentation_failed = false;
        let result = self.append_oem_directory(list, mask, flags, directory, |user| {
            if previous_cursor.is_none() {
                if let (Some(wait), Some((gdi, _))) = (wait.as_mut(), display.as_ref()) {
                    previous_cursor = Some(user.replace_cursor_selection(Some(wait.shape), None));
                    if let Err(error) = (wait.present)(user, gdi) {
                        presentation_failed = true;
                        return Err(error);
                    }
                }
            }
            Ok(())
        });
        let restored = if let Some((shape, fallback)) = previous_cursor {
            self.replace_cursor_selection(shape, fallback);
            match (wait, display.as_ref()) {
                (Some(wait), Some((gdi, _))) => (wait.present)(self, gdi),
                _ => Ok(()),
            }
        } else {
            Ok(())
        };
        let mut exhausted = !presentation_failed && result == Err(DirectoryError::User(Error::Capacity));
        let result = result.and_then(|last| {
            restored?;
            let result = self.append_oem_drives(list, flags, dos_drives, last);
            exhausted = result == Err(DirectoryError::User(Error::Capacity));
            result
        });
        if exhausted {
            self.notify_control(list, LBN_ERRSPACE);
        }
        // The parent can destroy the control while handling LBN_ERRSPACE.
        if self.is_window(list) {
            let refresh = self.set_listbox_directory_redraw(list, true, display);
            if result.is_ok() {
                refresh?;
            }
        }
        result
    }

    fn append_oem_directory(
        &mut self,
        list: WindowHandle,
        mask: [u8; 11],
        flags: u32,
        directory: &mut impl Directory,
        mut found: impl FnMut(&mut User) -> Result<(), Error>,
    ) -> Result<Option<u32>, DirectoryError> {
        let mut last = None;
        while let Some(item) = next_directory_item(directory, flags, DirectoryListing::Oem(mask), || found(self))? {
            last = Some(self.add_listbox_directory_item(list, item)?);
        }
        Ok(last)
    }

    fn append_oem_drives(
        &mut self,
        list: WindowHandle,
        flags: u32,
        dos_drives: u32,
        mut last: Option<u32>,
    ) -> Result<Option<u32>, DirectoryError> {
        if flags & DDL_DRIVES != 0 {
            for drive in (b'A'..=b'Z').filter(|&drive| dos_drives & (1 << (drive - b'A')) != 0) {
                let item = ListItem {
                    text: Name::new(&[b'[', b'-', drive, b'-', b']'])?,
                    directory: false,
                };
                last = Some(self.add_listbox_directory_item(list, item)?);
            }
        }
        Ok(last)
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
        let (list, caption) = self.directory_dialog_controls(dialog, list_id, caption_id)?;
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
            collect(&mut directory, flags, DirectoryListing::Dialog(pattern), &mut items)?
        } else {
            0
        };
        self.enter_dialog_directory(&mut directory, caption, None, None)?;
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

    /// USER.100 in a POSIX namespace, with DOS masks and caller-supplied drive rows.
    /// A directory operand becomes *.*. A wildcard operand retains its leaf mask.
    /// The opener receives the optional uppercase drive letter and the path, with
    /// a leading slash for a rooted path. The drive mask also validates the prefix.
    /// For an explicit drive, the directory supplies an absolute path within that drive.
    /// A missing literal returns false. A missing wildcard prefix uses that drive's cwd.
    #[inline(never)]
    pub fn dlg_dir_list_oem<D: RewindableDirectory>(
        &mut self,
        dialog: WindowHandle,
        search: &mut [u8],
        list_id: u32,
        caption_id: u32,
        flags: u32,
        dos_drives: u32,
        open_directory: impl FnMut(Option<u8>, &[u8]) -> Result<Option<D>, u32>,
    ) -> Result<bool, DirectoryError> {
        self.dlg_dir_list_oem_with_display(dialog, search, list_id, caption_id, flags, dos_drives, open_directory, None)
    }

    /// USER.100 with synchronous updates to the caption and both LISTBOX passes.
    pub fn dlg_dir_list_oem_on_display<D: RewindableDirectory>(
        &mut self,
        dialog: WindowHandle,
        search: &mut [u8],
        list_id: u32,
        caption_id: u32,
        flags: u32,
        dos_drives: u32,
        open_directory: impl FnMut(Option<u8>, &[u8]) -> Result<Option<D>, u32>,
        display: (&mut Gdi<'_>, DcHandle),
    ) -> Result<bool, DirectoryError> {
        self.dlg_dir_list_oem_with_display(
            dialog, search, list_id, caption_id, flags, dos_drives, open_directory, Some(display),
        )
    }

    #[inline(never)]
    fn dlg_dir_list_oem_with_display<D: RewindableDirectory>(
        &mut self,
        dialog: WindowHandle,
        search: &mut [u8],
        list_id: u32,
        caption_id: u32,
        flags: u32,
        dos_drives: u32,
        mut open_directory: impl FnMut(Option<u8>, &[u8]) -> Result<Option<D>, u32>,
        mut display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<bool, DirectoryError> {
        if flags & !OEM_FLAGS != 0 {
            return Err(Error::Unsupported.into());
        }
        let end = search.iter().position(|&byte| byte == 0).ok_or(Error::InvalidParameter)?;
        let (drive, input) = match &search[..end] {
            [letter, b':', tail @ ..] if letter.is_ascii_alphabetic() => {
                let drive = letter.to_ascii_uppercase();
                if dos_drives & (1 << (drive - b'A')) == 0 {
                    // USER.100 restores the previous drive and returns 1 at 1A:005B.
                    return Ok(true);
                }
                (Some(drive), tail)
            }
            input => (None, input),
        };
        if input.contains(&b':') {
            return Err(Error::Unsupported.into());
        }
        let (list, caption) = self.directory_dialog_controls(dialog, list_id, caption_id)?;
        let has_mask = input.iter().any(|&byte| matches!(byte, b'*' | b'?'));
        let (path, pattern) = if has_mask {
            match input.iter().rposition(|&byte| matches!(byte, b'/' | b'\\')) {
                Some(at) => (&input[..at.max(1)], &input[at + 1..]),
                None => (b".".as_slice(), input),
            }
        } else {
            (if input.is_empty() { b".".as_slice() } else { input }, ALL_FILES)
        };
        let length = pattern.len();
        if length >= search.len()
            || dos_name_fields(pattern, true).is_none()
            || path.iter().any(|&byte| matches!(byte, b'*' | b'?'))
        {
            return Err(Error::InvalidParameter.into());
        }

        let mut normalized = [0; MAX_TITLE_BYTES + 1];
        let path = if path.contains(&b'\\') {
            let normalized = normalized.get_mut(..path.len()).ok_or(Error::InvalidParameter)?;
            for (output, &byte) in normalized.iter_mut().zip(path) {
                *output = if byte == b'\\' { b'/' } else { byte };
            }
            normalized
        } else {
            path
        };
        let directory_flags = flags & (DDL_DIRECTORY | DDL_DRIVES);
        let mut directory = match open_directory(drive, path).map_err(DirectoryError::Filesystem)? {
            Some(directory) => directory,
            None if has_mask && path != b"." => open_directory(drive, b".")
                .map_err(DirectoryError::Filesystem)?
                .ok_or(Error::InvalidParameter)?,
            None => return Ok(false),
        };
        self.enter_dialog_directory(
            &mut directory, caption, drive,
            display.as_ref().map(|(gdi, dc)| (&**gdi, *dc)),
        )?;
        if has_mask {
            search.copy_within(end - length..end, 0);
        } else {
            search[..length].copy_from_slice(ALL_FILES);
        }
        search[length] = 0;
        if let (Some(caption), Some((gdi, dc))) = (caption, display.as_mut()) {
            self.update_window_on_display(caption, gdi, *dc)?;
        }
        if let Some(list) = list {
            if let Some((gdi, dc)) = display.as_mut() {
                self.send_local_message(Message::window(list, LB_RESETCONTENT, 0, 0), Some((gdi, *dc)))?;
            } else {
                self.reset_listbox(list)?;
            }
            let files = self.listbox_directory_oem_with_display(
                list, &search[..length], flags & !(DDL_DIRECTORY | DDL_DRIVES), &mut directory, 0,
                display.as_mut().map(|(gdi, dc)| (&mut **gdi, *dc)), None,
            );
            let directories = if directory_flags != 0 && self.is_window(list) {
                directory.rewind().map_err(DirectoryError::Filesystem).and_then(|()| {
                    self.listbox_directory_oem_with_display(
                        list, ALL_FILES, directory_flags | DDL_EXCLUSIVE, &mut directory, dos_drives,
                        display, None,
                    )
                })
            } else {
                Ok(None)
            };
            files.and(directories)?;
        }
        Ok(true)
    }

    fn directory_dialog_controls(
        &self,
        dialog: WindowHandle,
        list_id: u32,
        caption_id: u32,
    ) -> Result<(Option<WindowHandle>, Option<WindowHandle>), Error> {
        self.window(dialog)?;
        let list = if list_id == 0 {
            None
        } else {
            let list = self.get_dlg_item(dialog, list_id)?.ok_or(Error::InvalidWindow)?;
            self.listbox_len(list)?;
            Some(list)
        };
        let caption = if caption_id == 0 {
            None
        } else {
            let caption = self.get_dlg_item(dialog, caption_id)?.ok_or(Error::InvalidWindow)?;
            if self.window(caption)?.class != Some(ClassHandle::STATIC) {
                return Err(Error::InvalidClass);
            }
            Some(caption)
        };
        Ok((list, caption))
    }

    fn enter_dialog_directory(
        &mut self,
        directory: &mut impl Directory,
        caption: Option<WindowHandle>,
        drive: Option<u8>,
        display: Option<(&Gdi<'_>, DcHandle)>,
    ) -> Result<(), DirectoryError> {
        let mut current = [0; MAX_TITLE_BYTES + 1];
        let offset = usize::from(drive.is_some()) * 2;
        let len = directory
            .enter(caption.map(|_| &mut current[offset..]))
            .map_err(DirectoryError::Filesystem)?;
        let Some(caption) = caption else { return Ok(()) };
        let len = len.checked_add(offset).ok_or(Error::InvalidParameter)?;
        let path = current.get_mut(..len).ok_or(Error::InvalidParameter)?;
        let Some(drive) = drive else {
            return self.set_window_text(caption, path).map_err(Into::into);
        };
        if path.get(2) != Some(&b'/') {
            return Err(Error::InvalidParameter.into());
        }
        path[..2].copy_from_slice(&[drive, b':']);
        for byte in &mut path[2..] {
            if *byte == b'/' {
                *byte = b'\\';
            }
        }
        if let Some((gdi, dc)) = display {
            let width = self.get_client_rect(caption)?.right;
            let mut shortened = [0; MAX_TITLE_BYTES];
            let title = fit_oem_directory_caption(path, &mut shortened, width, gdi, dc)?;
            self.set_window_text(caption, title)?;
        } else {
            self.set_window_text(caption, path)?;
        }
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
        let Some(item) = self.selected_directory_item(dialog, list_id)? else {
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

    /// USER.99 formats the selected list text as a DOS path component.
    /// None means no selection. Some(true) identifies a directory or drive.
    pub fn dlg_dir_select_oem(
        &self,
        dialog: WindowHandle,
        list_id: u32,
        output: &mut [u8],
    ) -> Result<Option<bool>, Error> {
        let Some(item) = self.selected_directory_item(dialog, list_id)? else {
            return Ok(None);
        };
        let text = item.text.as_bytes();
        let (part, suffix, directory): (&[u8], &[u8], bool) = match text {
            [b'[', b'-', drive, b'-', b']'] => (core::slice::from_ref(drive), b":", true),
            [b'[', part @ .., b']'] => (part, b"\\", true),
            _ if self.oem_lead_bytes.caption_units(text).any(|unit| unit == u16::from(b'.')) =>
                (text, b"", false),
            _ => (text, b".", false),
        };
        let len = part.len() + suffix.len();
        let path = output.get_mut(..=len).ok_or(Error::InvalidParameter)?;
        path[..part.len()].copy_from_slice(part);
        path[part.len()..len].copy_from_slice(suffix);
        path[len] = 0;
        Ok(Some(directory))
    }

    fn selected_directory_item(
        &self,
        dialog: WindowHandle,
        list_id: u32,
    ) -> Result<Option<ListItem>, Error> {
        let list = self.get_dlg_item(dialog, list_id)?.ok_or(Error::InvalidWindow)?;
        self.current_listbox_item(list)
    }
}

fn fit_oem_directory_caption<'a>(
    path: &'a [u8],
    shortened: &'a mut [u8; MAX_TITLE_BYTES],
    width: i32,
    gdi: &Gdi<'_>,
    dc: DcHandle,
) -> Result<&'a [u8], Error> {
    if path.len() == 3 || gdi.text_extent(dc, path)?.x <= width {
        return Ok(path);
    }

    shortened[..7].copy_from_slice(&[path[0], b':', b'\\', b'.', b'.', b'.', b'\\']);
    for (index, &byte) in path[3..].iter().enumerate() {
        if byte == b'\\' {
            let suffix = &path[index + 4..];
            let length = 7 + suffix.len();
            if length <= shortened.len() {
                shortened[7..length].copy_from_slice(suffix);
                if gdi.text_extent(dc, &shortened[..length])?.x <= width {
                    return Ok(&shortened[..length]);
                }
            }
        }
    }
    Ok(&shortened[..6])
}

fn check_flags(flags: u32) -> Result<(), Error> {
    if flags & !FLAGS != 0 {
        return Err(Error::Unsupported);
    }
    Ok(())
}

fn collect(
    directory: &mut impl Directory,
    flags: u32,
    listing: DirectoryListing<'_>,
    output: &mut [ListItem],
) -> Result<usize, DirectoryError> {
    let mut count = 0;
    let mut files = 0;
    while let Some(item) = next_directory_item(directory, flags, listing, || Ok(()))? {
        if count == output.len() {
            return Err(Error::Capacity.into());
        }
        let index = if matches!(listing, DirectoryListing::Dialog(_)) && !item.directory {
            output.copy_within(files..count, files + 1);
            files += 1;
            files - 1
        } else {
            count
        };
        output[index] = item;
        count += 1;
    }
    Ok(count)
}

fn next_directory_item(
    directory: &mut impl Directory,
    flags: u32,
    listing: DirectoryListing<'_>,
    mut found: impl FnMut() -> Result<(), Error>,
) -> Result<Option<ListItem>, DirectoryError> {
    let exclusive = flags & DDL_EXCLUSIVE != 0;
    while let Some(entry) = directory.next_entry().map_err(DirectoryError::Filesystem)? {
        if entry.name.is_empty() || entry.name.contains(&b'/') {
            return Err(Error::InvalidParameter.into());
        }
        let is_dir = entry.attributes & DDL_DIRECTORY != 0;
        let admitted = if matches!(listing, DirectoryListing::Oem(_)) {
            // DOS FindFirst ignores readonly and archive when admitting entries.
            // USER then tests the returned attribute byte for any requested bit.
            entry.attributes & DOS_SEARCH_ATTRIBUTES & !flags == 0
        } else {
            let attributes = entry.attributes & ATTRIBUTES;
            attributes & !flags == 0 && (!exclusive || attributes != 0)
        };
        if !admitted {
            continue;
        }
        let name_matches = match listing {
            DirectoryListing::Oem(mask) => dos_name_fields(entry.name, false)
                .is_some_and(|name| mask.into_iter().zip(name).all(|(token, byte)| token == b'?' || token == byte)),
            DirectoryListing::Dialog(pattern) => is_dir || matches(pattern, entry.name),
            DirectoryListing::Posix(pattern) => matches(pattern, entry.name),
        };
        if !name_matches {
            continue;
        }
        if matches!(listing, DirectoryListing::Oem(_)) {
            found()?;
            if exclusive && entry.attributes & flags & OEM_ATTRIBUTES == 0 {
                continue;
            }
        }
        if entry.name == b"." {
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
        return Ok(Some(ListItem {
            text,
            directory: is_dir,
        }));
    }
    Ok(None)
}

// DOS 2 describes a leaf as two space-padded fields. FindFirst compares all
// eleven bytes, including any padding covered by '?' in the search fields.
fn dos_name_fields(name: &[u8], search: bool) -> Option<[u8; 11]> {
    let mut fields = [b' '; 11];
    if matches!(name, b"." | b"..") {
        fields[..name.len()].copy_from_slice(name);
        return Some(fields);
    }

    let dot = name.iter().position(|&byte| byte == b'.');
    let (base, extension) = match dot {
        Some(dot) => (&name[..dot], &name[dot + 1..]),
        None => (name, b"".as_slice()),
    };
    if base.is_empty()
        || base.iter().chain(extension).any(|&byte| {
            byte < b' ' || b".\"/\\[]:<>|+=;,".contains(&byte)
        })
        || (!search
            && (base.len() > 8 || extension.len() > 3
                || (dot.is_some() && extension.is_empty())
                || base.ends_with(b" ") || extension.ends_with(b" ")
                || name.iter().any(|byte| matches!(byte, b'*' | b'?'))))
    {
        return None;
    }

    let (name_field, ext_field) = fields.split_at_mut(8);
    for (field, part) in [(name_field, base), (ext_field, extension)] {
        for (index, &byte) in part.iter().take(field.len()).enumerate() {
            if byte == b'*' {
                field[index..].fill(b'?');
                break;
            }
            field[index] = byte.to_ascii_uppercase();
        }
    }
    Some(fields)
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
