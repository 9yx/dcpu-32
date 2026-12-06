use dcpu32_gpi::{bitmap::BitmapInfo, Point};

use super::PointerImage;
pub use dcpu32_gpi::pointer::{
    system_pointer_size, SPTR_APPICON, SPTR_ARROW, SPTR_FILE, SPTR_FOLDER, SPTR_ICONERROR,
    SPTR_ICONINFORMATION, SPTR_ICONQUESTION, SPTR_ICONWARNING, SPTR_ILLEGAL, SPTR_MOVE,
    SPTR_MULTFILE, SPTR_PROGRAM, SPTR_SIZE, SPTR_SIZENESW, SPTR_SIZENS, SPTR_SIZENWSE,
    SPTR_SIZEWE, SPTR_TEXT, SPTR_WAIT,
};
use dcpu32_gpi::pointer::{system_masks, DESKTOP_MASK_BYTES, DESKTOP_POINTER_SIDE};

impl PointerImage {
    pub fn from_system(id: i16, size: Point) -> Option<Self> {
        let (hotspot, pointer_size, masks) = system_masks(id)?;
        let side = DESKTOP_POINTER_SIDE as i32;
        let hotspot = Point::new(hotspot.x.checked_mul(size.x)? / side, hotspot.y.checked_mul(size.y)? / side);
        let info = BitmapInfo { width: side as u16, height: side as u16 * 2, bits: 1 };
        let (and, xor) = masks.split_at(DESKTOP_MASK_BYTES);
        Self::from_masks(info, [and, xor], size, hotspot, pointer_size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_shapes_have_distinct_masks_and_valid_hotspots() {
        let mut previous = [[0; 256]; 19];
        let ids = (SPTR_ARROW..=SPTR_ICONWARNING).chain(SPTR_ILLEGAL..=SPTR_PROGRAM);
        for (index, id) in ids.enumerate() {
            let image = PointerImage::from_system(id, Point::new(32, 32)).unwrap();
            assert_eq!(image.pointer_size, id < SPTR_APPICON || id >= SPTR_ILLEGAL);
            assert!((0..32).contains(&image.hotspot.x) && (0..32).contains(&image.hotspot.y));
            let bitmap = image.bitmap().unwrap();
            let (masks, stride) = bitmap.monochrome_rows().unwrap();
            assert_eq!(stride, 4);
            assert!(masks[..128].iter().any(|&byte| byte != 255));
            assert!(masks[128..].iter().any(|&byte| byte != 0));
            assert!(previous[..index].iter().all(|other| other != masks));
            previous[index].copy_from_slice(masks);
        }
        assert!(PointerImage::from_system(15, Point::new(32, 32)).is_none());
        assert!(PointerImage::from_system(SPTR_ARROW, Point::new(i32::MAX, 32)).is_none());
    }
}
