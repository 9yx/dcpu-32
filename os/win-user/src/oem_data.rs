//! Read-only data exported by ordinal by CompuData OEM USER.

const CLASS_OFFSETS: &[u8] = &[0, 7, 12, 19, 27];
const COLOR_OFFSETS: &[u8] = &[0, 10, 21, 33, 47, 52, 59, 71, 80, 91];
const CLASS_NAMES: &[u8] = b"Button\0Edit\0Static\0ListBox\0ScrollBar\0";
const COLOR_NAMES: &[u8] = b"Scrollbar\0Background\0ActiveTitle\0InactiveTitle\0Menu\0Window\0WindowFrame\0MenuText\0WindowText\0TitleText\0";

/// Return the OEM byte layout, including string terminators and packed name tables.
pub fn export(ordinal: u32) -> Option<&'static [u8]> {
    Some(match ordinal {
        367 => b"0\0",
        418 => b"DISPLAY\0",
        433 => b"OEMBIN\0",
        445 => b"SwapMouseButton\0",
        446 => b"windows\0",
        447 => b"DoubleClickSpeed\0",
        448 => b"CursorBlinkRate\0",
        449 => COLOR_OFFSETS,
        450 => b"\0",
        451 => COLOR_NAMES,
        452 => b"colors\0",
        453 => b"fonts\0",
        454 => b"\\XCHG.$$$\0",
        456 => &CLASS_NAMES[7..],
        458 => &CLASS_NAMES[12..],
        461 => CLASS_NAMES,
        463 => &CLASS_NAMES[27..],
        466 => &CLASS_NAMES[19..],
        472 => CLASS_OFFSETS,
        473 => b"CtlFont\0",
        517 => b"\\*.*\0",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::export;

    #[test]
    fn class_ordinals_point_into_the_indexed_table() {
        let classes = export(461).unwrap();
        for (&offset, ordinal) in export(472).unwrap().iter().zip([461, 456, 458, 466, 463]) {
            assert_eq!(export(ordinal), Some(&classes[usize::from(offset)..]));
        }
        let colors = export(451).unwrap();
        let starts = (0..colors.len())
            .filter(|&index| index == 0 || colors[index - 1] == 0)
            .map(|index| index as u8);
        assert!(starts.eq(export(449).unwrap().iter().copied()));
        assert_eq!(export(450), Some(b"\0".as_slice()));
        assert!(export(0).is_none());
    }
}
