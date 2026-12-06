//! Menu resources emitted for OS/2 1.1 Presentation Manager.

use dcpu32_ne_resources::{os2, InvalidResource};
use super::RectL;

const RT_MENU: u16 = 3;
const HEADER_BYTES: usize = 10;
const ITEM_BYTES: usize = 4;
pub const MIS_BITMAP: u16 = 0x0002;
const MIS_SEPARATOR: u16 = 0x0004;
const MIS_SUBMENU: u16 = 0x0010;

pub const WC_MENU: u32 = 0xffff_0004;
pub const MM_INSERTITEM: u32 = 0x0180;
pub const MM_DELETEITEM: u32 = 0x0181;
pub const MM_QUERYITEM: u32 = 0x0182;
pub const MM_SETITEM: u32 = 0x0183;
pub const MM_QUERYITEMCOUNT: u32 = 0x0184;
pub const MM_STARTMENUMODE: u32 = 0x0185;
pub const MM_ENDMENUMODE: u32 = 0x0186;
pub const MM_REMOVEITEM: u32 = 0x0188;
pub const MM_SELECTITEM: u32 = 0x0189;
pub const MM_QUERYSELITEMID: u32 = 0x018a;
pub const MM_QUERYITEMTEXT: u32 = 0x018b;
pub const MM_QUERYITEMTEXTLENGTH: u32 = 0x018c;
pub const MM_SETITEMHANDLE: u32 = 0x018d;
pub const MM_SETITEMTEXT: u32 = 0x018e;
pub const MM_ITEMPOSITIONFROMID: u32 = 0x018f;
pub const MM_ITEMIDFROMPOSITION: u32 = 0x0190;
pub const MM_QUERYITEMATTR: u32 = 0x0191;
pub const MM_SETITEMATTR: u32 = 0x0192;
pub const MM_ISITEMVALID: u32 = 0x0193;

/// Native MENUITEM returned by the menu control.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(C)]
pub struct MenuItemInfo {
    pub position: i16,
    pub style: u16,
    pub attributes: u16,
    pub id: u16,
    pub submenu: u32,
    /// With MIS_BITMAP, a nonzero value passed for a new image addresses a live
    /// native GPI Bitmap borrowed until the local synchronous message returns.
    pub handle: u32,
}

/// Native owner-draw data. The presentation space is borrowed for the callback.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct OwnerItem {
    pub window: u32,
    pub presentation_space: *mut (),
    pub state: u16,
    pub attributes: u16,
    pub old_state: u16,
    pub old_attributes: u16,
    pub rect: RectL,
    pub id: u16,
    pub handle: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MenuTemplate<'a> {
    records: &'a [u8],
    count: u16,
    pub code_page: u16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MenuItem<'a> {
    /// OS/2 1.1 packs style and attributes in a single word.
    pub flags: u16,
    pub id: u16,
    pub text: &'a [u8],
    pub submenu: Option<MenuTemplate<'a>>,
}

impl<'a> MenuItem<'a> {
    pub fn bitmap(self, module: &'a [u8]) -> Result<Option<&'a [u8]>, InvalidResource> {
        if self.flags & MIS_BITMAP == 0 { return Ok(None); }
        let id = match self.text {
            [0xff, low, high] => Some(u16::from_le_bytes([*low, *high])),
            [b'#', digits @ ..] if !digits.is_empty() && digits.iter().all(u8::is_ascii_digit) =>
                core::str::from_utf8(digits).ok().and_then(|text| text.parse().ok()),
            _ => None,
        };
        match id {
            Some(id) => os2::resource(module, 2, id),
            None => Ok(None),
        }
    }
}

impl<'a> MenuTemplate<'a> {
    pub fn from_module(module: &'a [u8], id: u16) -> Result<Option<Self>, InvalidResource> {
        os2::resource(module, RT_MENU, id)?.map(Self::parse).transpose()
    }

    pub fn parse(bytes: &'a [u8]) -> Result<Self, InvalidResource> {
        let (menu, _) = Self::prefix(bytes)?;
        let mut available_windows = super::WINDOW_CAPACITY;
        menu.validate(&mut available_windows)?;
        Ok(menu)
    }

    fn prefix(bytes: &'a [u8]) -> Result<(Self, &'a [u8]), InvalidResource> {
        let header = bytes.get(..HEADER_BYTES).ok_or(InvalidResource)?;
        // Build 4.99 uses version 0 with four-byte item records.
        if word(header, 2) != 0 || usize::from(word(header, 6)) != ITEM_BYTES {
            return Err(InvalidResource);
        }
        let size = usize::from(word(header, 0));
        let records = bytes.get(HEADER_BYTES..size).ok_or(InvalidResource)?;
        let menu = Self {
            records,
            count: word(header, 8),
            code_page: word(header, 4),
        };
        Ok((menu, &bytes[size..]))
    }

    fn validate(self, windows: &mut usize) -> Result<(), InvalidResource> {
        // Each submenu needs its own PM window.
        *windows = windows.checked_sub(1).ok_or(InvalidResource)?;
        let mut records = self.records;
        for _ in 0..self.count {
            let (item, tail) = item_prefix(records)?;
            if let Some(submenu) = item.submenu {
                submenu.validate(windows)?;
            }
            records = tail;
        }
        if !records.is_empty() {
            return Err(InvalidResource);
        }
        Ok(())
    }

    pub fn items(self) -> impl ExactSizeIterator<Item = MenuItem<'a>> + 'a {
        let mut records = self.records;
        (0..self.count).map(move |_| {
            let (item, tail) = item_prefix(records).expect("validated menu item");
            records = tail;
            item
        })
    }
}

fn item_prefix(bytes: &[u8]) -> Result<(MenuItem<'_>, &[u8]), InvalidResource> {
    let header = bytes.get(..ITEM_BYTES).ok_or(InvalidResource)?;
    let flags = word(header, 0);
    let id = word(header, 2);
    let mut tail = &bytes[ITEM_BYTES..];
    let mut text = &tail[..0];
    if flags & MIS_SEPARATOR == 0 {
        let end = if flags & MIS_BITMAP != 0 && tail.starts_with(&[0xff]) {
            if tail.get(3) != Some(&0) { return Err(InvalidResource); }
            3
        } else {
            tail.iter().position(|&byte| byte == 0).ok_or(InvalidResource)?
        };
        text = &tail[..end];
        tail = &tail[end + 1..];
    }
    let submenu = if flags & MIS_SUBMENU != 0 {
        let (menu, rest) = MenuTemplate::prefix(tail)?;
        tail = rest;
        Some(menu)
    } else {
        None
    };
    Ok((MenuItem { flags, id, text, submenu }, tail))
}

fn word(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

#[cfg(test)]
mod tests {
    use super::*;

    const MENU: [u8; 39] = [
        39, 0, 0, 0, 0x52, 0x03, 4, 0, 2, 0,
        0x11, 0, 1, 0, b'~', b'F', 0,
        18, 0, 0, 0, 0x52, 0x03, 4, 0, 1, 0,
        1, 0x40, 100, 0, b'R', b'u', b'n', 0,
        4, 0, 0xff, 0xff,
    ];

    #[test]
    fn reads_legacy_records_with_a_submenu_and_separator() {
        let menu = MenuTemplate::parse(&MENU).unwrap();
        let mut items = menu.items();
        assert_eq!(items.len(), 2);
        let first = items.next().unwrap();
        assert_eq!((first.flags, first.id, first.text), (0x11, 1, b"~F".as_slice()));
        let command = first.submenu.unwrap().items().next().unwrap();
        assert_eq!((command.flags, command.id, command.text), (0x4001, 100, b"Run".as_slice()));
        let separator = items.next().unwrap();
        assert_eq!((separator.flags, separator.id, separator.text), (4, u16::MAX, b"".as_slice()));
        assert_eq!(items.next(), None);
    }

    #[test]
    fn rejects_invalid_lengths_counts_and_text_inside_submenus() {
        for (offset, value) in [(0, 38), (8, 1), (17, 19), (25, 2), (34, b'!')] {
            let mut malformed = MENU;
            malformed[offset] = value;
            assert_eq!(MenuTemplate::parse(&malformed), Err(InvalidResource));
        }
    }
}
