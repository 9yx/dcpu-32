//! Monochrome stock bitmaps for the native PM theme.

use super::{BitmapInfo, BitmapResource, DriverKind, GpiError, GpiResult, LoadBitmap};
use crate::pointer::{glyph, outline, SPTR_FILE, SPTR_FOLDER, SPTR_PROGRAM};

pub const SBMP_SYSMENU: u16 = 1;
pub const SBMP_SBUPARROW: u16 = 2;
pub const SBMP_SBDNARROW: u16 = 3;
pub const SBMP_SBRGARROW: u16 = 4;
pub const SBMP_SBLFARROW: u16 = 5;
pub const SBMP_MENUCHECK: u16 = 6;
pub const SBMP_CHECKBOXES: u16 = 7;
pub const SBMP_BTNCORNERS: u16 = 8;
pub const SBMP_MINBUTTON: u16 = 9;
pub const SBMP_MAXBUTTON: u16 = 10;
pub const SBMP_RESTOREBUTTON: u16 = 11;
pub const SBMP_CHILDSYSMENU: u16 = 12;
pub const SBMP_DRIVE: u16 = 15;
pub const SBMP_FILE: u16 = 16;
pub const SBMP_FOLDER: u16 = 17;
pub const SBMP_TREEPLUS: u16 = 18;
pub const SBMP_TREEMINUS: u16 = 19;
pub const SBMP_PROGRAM: u16 = 22;
pub const SBMP_MENUATTACHED: u16 = 23;
pub const SBMP_SIZEBOX: u16 = 24;

pub fn system_bitmap_info(id: u16) -> Option<BitmapInfo> {
    let (width, height) = match id {
        SBMP_SYSMENU | SBMP_CHILDSYSMENU => (26, 14),
        SBMP_SBUPARROW | SBMP_SBDNARROW => (15, 16),
        SBMP_SBRGARROW | SBMP_SBLFARROW => (20, 13),
        SBMP_MENUCHECK | SBMP_SIZEBOX => (16, 16),
        SBMP_CHECKBOXES => (56, 33),
        SBMP_BTNCORNERS => (30, 10),
        SBMP_MINBUTTON | SBMP_MAXBUTTON | SBMP_RESTOREBUTTON => (25, 14),
        SBMP_DRIVE | SBMP_FILE | SBMP_FOLDER | SBMP_PROGRAM => (27, 14),
        SBMP_TREEPLUS | SBMP_TREEMINUS => (18, 14),
        SBMP_MENUATTACHED => (8, 8),
        _ => return None,
    };
    Some(BitmapInfo { width, height, bits: 1 })
}

impl LoadBitmap<'_, '_> {
    /// Create an independent writable copy of a system bitmap.
    pub fn initialize_system(&mut self, id: u16) -> GpiResult<()> {
        let info = system_bitmap_info(id).ok_or(GpiError::INVALID_PARAMETER)?;
        let mut pixels = [0; 8 * 33];
        let raster = &mut pixels[..info.byte_len()?];
        for (y, row) in raster.chunks_exact_mut(info.stride()?).enumerate() {
            for x in 0..usize::from(info.width) {
                if ink(id, x as i32, y as i32, info) {
                    info.set_index(row, x, 1);
                }
            }
        }
        self.initialize_for_driver(DriverKind::Raster, BitmapResource {
            info, colors: &[[255, 255, 255], [0, 0, 0]], pixels: raster,
        }, 0, 0)
    }
}

fn check_mark(x: i32, y: i32) -> bool {
    ((-4..=0).contains(&x) && (-3..=-2).contains(&(x + y)))
        || ((1..=5).contains(&x) && (-3..=-2).contains(&(y - x)))
}

fn arrow(across: i32, along: i32) -> bool {
    ((0..=4).contains(&along) && across.abs() <= 4 - along)
        || ((-4..0).contains(&along) && across.abs() <= 1)
}

fn checkbox_atlas(x: i32, y: i32) -> bool {
    let (column, band) = (x / 14, y / 11);
    let (x, y) = (x % 14 - 6, y % 11 - 5);
    let checked = column & 1 != 0;
    let pressed = column >= 2;
    if band == 1 {
        let radius = x * x + y * y;
        return (15..=24).contains(&radius) || (checked && radius <= 4) || (pressed && radius == 9);
    }
    outline(x, y, -4, 4, -4, 4)
        || (pressed && outline(x, y, -3, 3, -3, 3))
        || (checked && if band == 0 { x.abs() <= 2 && y == 0 } else { check_mark(x, y) && x < 4 })
}

fn ink(id: u16, x: i32, y: i32, info: BitmapInfo) -> bool {
    let (cx, cy) = (x - i32::from(info.width) / 2, y - i32::from(info.height) / 2);
    match id {
        SBMP_SYSMENU | SBMP_CHILDSYSMENU => {
            let half = if id == SBMP_SYSMENU { 8 } else { 5 };
            outline(cx, cy, -half, half, -4, 4) || ((-1..=1).contains(&cy) && cx.abs() < half - 2)
        }
        SBMP_SBUPARROW => arrow(cx, cy),
        SBMP_SBDNARROW => arrow(cx, -cy),
        SBMP_SBRGARROW => arrow(cy, cx),
        SBMP_SBLFARROW => arrow(cy, -cx),
        SBMP_MENUCHECK => check_mark(cx, cy),
        SBMP_CHECKBOXES => checkbox_atlas(x, y),
        SBMP_BTNCORNERS => {
            let (tile, x) = (x / 10, x % 10);
            let outer = outline(x, y, 1, 8, 1, 8) && !((x == 1 || x == 8) && (y == 1 || y == 8));
            match tile {
                0 => outer,
                1 => outer || outline(x, y, 3, 6, 3, 6),
                _ => outer && (x <= 2 || y <= 2),
            }
        }
        SBMP_MINBUTTON => cx.abs() <= 4 && (-3..=-2).contains(&cy),
        SBMP_MAXBUTTON => outline(cx, cy, -5, 5, -4, 4) || (cy == 3 && cx.abs() < 5),
        SBMP_RESTOREBUTTON => outline(cx, cy, -5, 2, -4, 1)
            || (outline(cx, cy, -2, 5, -1, 4) && (cx > 2 || cy > 1)),
        SBMP_DRIVE => outline(cx, cy, -7, 7, -3, 3) || (cy == -1 && cx.abs() < 7)
            || (cy == 1 && (3..=4).contains(&cx)),
        SBMP_FILE => glyph(SPTR_FILE, cx + 7, cy + 7),
        SBMP_FOLDER => glyph(SPTR_FOLDER, cx + 7, cy + 7),
        SBMP_PROGRAM => glyph(SPTR_PROGRAM, cx + 7, cy + 7),
        SBMP_TREEPLUS | SBMP_TREEMINUS => outline(cx, cy, -4, 4, -4, 4)
            || (cx.abs() <= 2 && cy == 0) || (id == SBMP_TREEPLUS && cx == 0 && cy.abs() <= 2),
        SBMP_MENUATTACHED => (0..=3).contains(&cx) && cy.abs() <= 3 - cx,
        SBMP_SIZEBOX => matches!(x - y, 4 | 8 | 12) && x >= 5 && y <= 10,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bitmap::delete_bitmap, Gpi, Point, Rgb};

    #[test]
    fn stock_identifiers_produce_complete_nonempty_rasters() {
        let mut count = 0;
        for id in 0..=25 {
            let mut pixels = [0; 264];
            let mut palette = [Rgb::BLACK; 2];
            let mut slot = None;
            let mut load = LoadBitmap { storage: Some((&mut pixels, &mut palette)), slot: &mut slot };
            let result = load.initialize_system(id);
            if matches!(id, 1..=12 | 15..=19 | 22..=24) {
                let info = system_bitmap_info(id).unwrap();
                let bitmap = slot.unwrap();
                let (raster, stride) = bitmap.monochrome_rows().unwrap();
                assert!(result.is_ok());
                assert_eq!(bitmap.parameters(), info);
                assert_eq!(raster.len(), stride * usize::from(info.height));
                assert!(raster.iter().any(|&byte| byte != 0));
                count += 1;
            } else {
                assert_eq!(result, Err(GpiError::INVALID_PARAMETER));
                assert!(load.storage.is_some() && load.slot.is_none());
            }
        }
        assert_eq!(count, 20);
    }

    #[test]
    fn system_bitmap_can_be_edited_and_deleted_without_changing_later_copies() {
        let mut scratch = [0; 256];
        let mut pixels = [0; 64];
        let mut palette = [Rgb::BLACK; 2];
        let mut slot = None;
        let mut ps = Gpi::new_memory(&mut scratch, 16, 16, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        LoadBitmap { storage: Some((&mut pixels, &mut palette)), slot: &mut slot }
            .initialize_system(SBMP_MENUCHECK).unwrap();
        ps.set_bitmap(&mut slot).unwrap();
        assert_eq!(ps.pel_at(Point::default()), Ok(Rgb::WHITE));
        ps.set_foreground(-1).unwrap();
        ps.set_pel_at(Point::default()).unwrap();
        ps.set_bitmap(&mut slot).unwrap();
        assert_eq!(slot.as_ref().unwrap().monochrome_rows().unwrap().0[0] & 0x80, 0x80);
        delete_bitmap(&mut slot).unwrap();

        let mut pixels = [0xff; 64];
        let mut palette = [Rgb::BLACK; 2];
        let mut slot = None;
        LoadBitmap { storage: Some((&mut pixels, &mut palette)), slot: &mut slot }
            .initialize_system(SBMP_MENUCHECK).unwrap();
        assert_eq!(slot.as_ref().unwrap().monochrome_rows().unwrap().0[0], 0);
    }
}
