use super::{Item, MenuBitmapSource, MenuHandle, MenuItemKind, Name, SharedMenuBitmap, MAX_ITEMS, STATE_BITS};
use crate::{Error, Point, User};
use dcpu32_gdi::Gdi;

const ITEM_HEADER_BYTES: usize = 7;

#[derive(Clone, Copy)]
pub(super) struct MenuTreeEdit {
    pub menu: MenuHandle,
    pub index: usize,
    pub replacing: bool,
    pub item: Option<Item>,
}

#[derive(Clone, Copy)]
struct MenuTreeOrigin {
    payload: u32,
    end: usize,
}

impl User {
    /// Encode a detached or attached text menu tree using 32-bit command IDs.
    /// The caller supplies the buffer and publishes it only after a successful result.
    pub fn encode_menu_tree(&self, menu: MenuHandle, output: &mut [u8]) -> Result<usize, Error> {
        self.encode_edited_menu_tree(menu, None, None, output)
    }

    /// Encode a menu tree using the supplied arena for local bitmap handles.
    pub fn encode_menu_tree_with_graphics(
        &self, menu: MenuHandle, gdi: &Gdi<'_>, output: &mut [u8],
    ) -> Result<usize, Error> {
        self.encode_edited_menu_tree(menu, None, Some(gdi), output)
    }

    pub(super) fn encode_edited_menu_tree(
        &self, menu: MenuHandle, edit: Option<MenuTreeEdit>, gdi: Option<&Gdi<'_>>, output: &mut [u8],
    ) -> Result<usize, Error> {
        let mut tail = &mut *output;
        self.write_menu_tree(menu, edit, gdi, &mut tail)?;
        let remaining = tail.len();
        Ok(output.len() - remaining)
    }

    fn write_menu_tree(
        &self, handle: MenuHandle, edit: Option<MenuTreeEdit>, gdi: Option<&Gdi<'_>>, tail: &mut &mut [u8],
    ) -> Result<(), Error> {
        let menu = self.menus.menu(handle)?;
        let here = edit.filter(|edit| edit.menu == handle);
        let len = here.map_or(menu.len, |edit| {
            menu.len + usize::from(edit.item.is_some()) - usize::from(edit.replacing)
        });
        write_field(tail, &[len as u8])?;
        for index in 0..=menu.len {
            if let Some(edit) = here.filter(|edit| edit.index == index) {
                if let Some(item) = edit.item {
                    self.write_menu_tree_item(item, None, gdi, tail)?;
                }
                if edit.replacing {
                    continue;
                }
            }
            if index < menu.len {
                let item = menu.items[index].unwrap();
                self.write_menu_tree_item(item, edit, gdi, tail)?;
            }
        }
        Ok(())
    }

    fn write_menu_tree_item(
        &self, item: Item, edit: Option<MenuTreeEdit>, gdi: Option<&Gdi<'_>>, tail: &mut &mut [u8],
    ) -> Result<(), Error> {
        let (tag, id) = match item.kind {
            MenuItemKind::Command(id) => (1, id),
            MenuItemKind::Separator => (2, 0),
            MenuItemKind::SeparatorWithId(id) => (3, id),
            MenuItemKind::Popup(_) => (4, 0),
            MenuItemKind::BitmapCommand(id, _) | MenuItemKind::SharedBitmapCommand(id, _) => (5, id),
            MenuItemKind::BitmapPopup(..) | MenuItemKind::SharedBitmapPopup(..) => (6, 0),
        };
        let label = item.label.as_bytes();
        let [a, b, c, d] = id.to_le_bytes();
        write_field(tail, &[tag, item.state as u8, a, b, c, d, label.len() as u8])?;
        write_field(tail, label)?;
        if let Some(bitmap) = item.kind.bitmap() {
            self.write_embedded_bitmap(bitmap.source, gdi, tail)?;
        }
        if let Some(popup) = item.popup() {
            self.write_menu_tree(popup, edit, gdi, tail)?;
        }
        Ok(())
    }

    fn write_embedded_bitmap(
        &self, source: MenuBitmapSource, gdi: Option<&Gdi<'_>>, tail: &mut &mut [u8],
    ) -> Result<(), Error> {
        let (header, bytes) = core::mem::take(tail).split_at_mut_checked(2).ok_or(Error::Capacity)?;
        let len = match source {
            MenuBitmapSource::Local(handle) => {
                gdi.ok_or(Error::Unsupported)?.encode_bitmap_packet(handle, bytes)?.len()
            }
            source => {
                let session = self.system_menu_session.ok_or(Error::InvalidParameter)?;
                session.workspace(|scratch| {
                    let packet = self.read_menu_bitmap_packet(source, scratch)?;
                    bytes.get_mut(..packet.len()).ok_or(Error::Capacity)?.copy_from_slice(packet);
                    Ok(packet.len())
                })?
            }
        };
        embedded_bitmap_size(&bytes[..len])?;
        let encoded_len = u16::try_from(len).map_err(|_| Error::Capacity)?;
        header.copy_from_slice(&encoded_len.to_le_bytes());
        *tail = &mut bytes[len..];
        Ok(())
    }

    /// Build a caller-owned tree with local menu handles. Failure releases all
    /// menus allocated for the input packet.
    pub fn decode_menu_tree(&mut self, input: &[u8]) -> Result<MenuHandle, Error> {
        self.decode_menu_tree_packet(input, None)
    }

    pub(crate) fn decode_shared_menu_tree(
        &mut self, input: &[u8], payload: u32, start: usize,
    ) -> Result<MenuHandle, Error> {
        let end = start.checked_add(input.len()).ok_or(Error::InvalidParameter)?;
        self.decode_menu_tree_packet(input, Some(MenuTreeOrigin { payload, end }))
    }

    fn decode_menu_tree_packet(
        &mut self, mut input: &[u8], origin: Option<MenuTreeOrigin>,
    ) -> Result<MenuHandle, Error> {
        let menu = self.read_menu_tree(&mut input, origin)?;
        if !input.is_empty() {
            self.menus.destroy_tree(menu);
            return Err(Error::InvalidParameter);
        }
        Ok(menu)
    }

    pub(crate) fn bind_shared_menu_tree_bitmaps(
        &mut self, menu: MenuHandle, payload: u32, start: usize, mut input: &[u8],
    ) -> Result<(), Error> {
        let end = start.checked_add(input.len()).ok_or(Error::InvalidParameter)?;
        self.bind_menu_tree_bitmaps(menu, MenuTreeOrigin { payload, end }, &mut input)?;
        if !input.is_empty() {
            return Err(Error::InvalidParameter);
        }
        Ok(())
    }

    fn bind_menu_tree_bitmaps(
        &mut self, menu: MenuHandle, origin: MenuTreeOrigin, tail: &mut &[u8],
    ) -> Result<(), Error> {
        let (&count, rest) = tail.split_first().ok_or(Error::InvalidParameter)?;
        *tail = rest;
        let len = self.menus.menu(menu)?.len;
        if usize::from(count) != len {
            return Err(Error::InvalidParameter);
        }
        for index in 0..len {
            let item = self.menus.menu(menu)?.items[index].ok_or(Error::InvalidParameter)?;
            let (header, bytes) = tail.split_at_checked(ITEM_HEADER_BYTES).ok_or(Error::InvalidParameter)?;
            *tail = bytes.get(usize::from(header[6])..).ok_or(Error::InvalidParameter)?;
            if matches!(header[0], 5 | 6) {
                let bitmap = read_embedded_bitmap(tail, Some(origin))?;
                let kind = item.kind.with_bitmap_source(bitmap.source);
                self.menus.menu_mut(menu)?.items[index] = Some(Item { kind, ..item });
            }
            if let Some(child) = item.popup() {
                self.bind_menu_tree_bitmaps(child, origin, tail)?;
            }
        }
        Ok(())
    }

    fn read_menu_tree(&mut self, tail: &mut &[u8], origin: Option<MenuTreeOrigin>) -> Result<MenuHandle, Error> {
        let (&len, rest) = tail.split_first().ok_or(Error::InvalidParameter)?;
        let len = usize::from(len);
        if len > MAX_ITEMS {
            return Err(Error::InvalidParameter);
        }
        *tail = rest;
        let menu = self.create_menu()?;
        for position in 0..len {
            match self.read_menu_tree_item(tail, origin) {
                Ok(item) => self.menus.menu_mut(menu)?.insert(position, item),
                Err(error) => {
                    self.menus.destroy_tree(menu);
                    return Err(error);
                }
            }
        }
        Ok(menu)
    }

    fn read_menu_tree_item(&mut self, tail: &mut &[u8], origin: Option<MenuTreeOrigin>) -> Result<Item, Error> {
        let (header, bytes) = tail.split_at_checked(ITEM_HEADER_BYTES).ok_or(Error::InvalidParameter)?;
        let (label, rest) = bytes.split_at_checked(usize::from(header[6])).ok_or(Error::InvalidParameter)?;
        let label = Name::new(label)?;
        let state = u32::from(header[1]);
        if state & !STATE_BITS != 0 {
            return Err(Error::InvalidParameter);
        }
        *tail = rest;
        let id = u32::from_le_bytes(header[2..6].try_into().unwrap());
        let kind = match (header[0], id) {
            (1, id) => MenuItemKind::Command(id),
            (2, 0) if label.as_bytes().is_empty() => MenuItemKind::Separator,
            (3, id) if label.as_bytes().is_empty() => MenuItemKind::SeparatorWithId(id),
            (4, 0) => MenuItemKind::Popup(self.read_menu_tree(tail, origin)?),
            (5, id) if label.as_bytes().is_empty() => {
                MenuItemKind::SharedBitmapCommand(id, read_embedded_bitmap(tail, origin)?)
            }
            (6, 0) if label.as_bytes().is_empty() => {
                let bitmap = read_embedded_bitmap(tail, origin)?;
                MenuItemKind::SharedBitmapPopup(self.read_menu_tree(tail, origin)?, bitmap)
            }

            _ => return Err(Error::InvalidParameter),
        };
        Ok(Item { kind, label, state, bar_size: None, shared_system_slot: None, shared_tree: None })
    }
}

fn read_embedded_bitmap(
    tail: &mut &[u8], origin: Option<MenuTreeOrigin>,
) -> Result<SharedMenuBitmap, Error> {
    let origin = origin.ok_or(Error::InvalidParameter)?;
    let (length, rest) = tail.split_first_chunk::<2>().ok_or(Error::InvalidParameter)?;
    let len = usize::from(u16::from_le_bytes(*length));
    let (packet, remaining) = rest.split_at_checked(len).ok_or(Error::InvalidParameter)?;
    let size = embedded_bitmap_size(packet)?;
    let source = MenuBitmapSource::Tree { payload: origin.payload, start: origin.end - rest.len(), len };
    *tail = remaining;
    Ok(SharedMenuBitmap { source, size })
}

fn embedded_bitmap_size(packet: &[u8]) -> Result<Point, Error> {
    let (info, _) = dcpu32_gdi::decode_bitmap_packet(packet).map_err(|_| Error::InvalidParameter)?;
    if !matches!((info.planes, info.bits_per_pixel), (1, 1 | 24 | 32) | (3, 1)) {
        return Err(Error::InvalidParameter);
    }
    Ok(Point::new(
        i32::try_from(info.width).map_err(|_| Error::InvalidParameter)?,
        i32::try_from(info.height).map_err(|_| Error::InvalidParameter)?,
    ))
}

fn write_field(tail: &mut &mut [u8], value: &[u8]) -> Result<(), Error> {
    let (field, rest) = core::mem::take(tail).split_at_mut_checked(value.len()).ok_or(Error::Capacity)?;
    field.copy_from_slice(value);
    *tail = rest;
    Ok(())
}
