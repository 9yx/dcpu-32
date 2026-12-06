use dcpu32_win_user::pmwin::{DialogClass, DialogTemplate};

const PAYLOAD: usize = 14 + 4 * 30;
const CLASS_OFFSET: usize = PAYLOAD;
const TEXT_OFFSET: usize = CLASS_OFFSET + 6;
const DATA_OFFSET: usize = TEXT_OFFSET + 6;
const SIZE: usize = DATA_OFFSET + 4;

fn put_word(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn template() -> [u8; SIZE] {
    let mut bytes = [0; SIZE];
    for (offset, value) in [(0, SIZE as u16), (4, 850), (6, 14), (8, 1), (10, 2)] {
        put_word(&mut bytes, offset, value);
    }
    for (index, (id, children, class)) in [(200, 2, 1), (13, 1, 0), (14, 0, 5), (15, 0, 3)].into_iter().enumerate() {
        let start = 14 + index * 30;
        put_word(&mut bytes, start + 2, children);
        put_word(&mut bytes, start + 6, class);
        put_word(&mut bytes, start + 24, id);
        put_word(&mut bytes, start + 26, u16::MAX);
        put_word(&mut bytes, start + 28, u16::MAX);
    }
    put_word(&mut bytes, 14 + 28, DATA_OFFSET as u16);
    let named = 14 + 30;
    put_word(&mut bytes, named + 4, 6);
    put_word(&mut bytes, named + 6, CLASS_OFFSET as u16);
    put_word(&mut bytes, named + 8, 6);
    put_word(&mut bytes, named + 10, TEXT_OFFSET as u16);
    bytes[named + 12..named + 16].copy_from_slice(&0x8001_0001_u32.to_le_bytes());
    for (offset, value) in [(16, -6_i16), (18, 12), (20, 45), (22, 8)] {
        bytes[named + offset..named + offset + 2].copy_from_slice(&value.to_le_bytes());
    }
    bytes[CLASS_OFFSET..TEXT_OFFSET].copy_from_slice(b"Custom");
    bytes[TEXT_OFFSET..DATA_OFFSET].copy_from_slice(b"Caf\x82%0");
    bytes[DATA_OFFSET..].copy_from_slice(&[1, 2, 3, 4]);
    bytes
}

#[test]
fn reads_os2_preorder_items_and_retains_template_bytes() {
    let raw = template();
    let dialog = DialogTemplate::parse(&raw).unwrap();
    assert_eq!(dialog.code_page, 850);
    assert_eq!(dialog.focus_index, Some(2));
    let items = dialog.items().collect::<Vec<_>>();
    assert_eq!(items.iter().map(|item| (item.id, item.children)).collect::<Vec<_>>(), [
        (200, 2), (13, 1), (14, 0), (15, 0),
    ]);
    assert_eq!(items[0].class, DialogClass::System(1));
    assert_eq!(items[0].control_data, Some(&raw[DATA_OFFSET..]));
    assert_eq!(items[1].class, DialogClass::Named(b"Custom"));
    assert_eq!(items[1].text, b"Caf\x82%0");
    assert_eq!(items[1].style, 0x8001_0001);
    assert_eq!(items[1].position, [-6, 12, 45, 8]);
    assert!(items[2].presentation.is_none());
    assert!(items[2].text.is_empty());
}

#[test]
fn retrieves_rt_dialog_from_os2_ne_resource_segments() {
    let mut module = [0; 160 + SIZE + 7];
    module[..2].copy_from_slice(b"MZ");
    module[60] = 64;
    module[64..66].copy_from_slice(b"NE");
    for (offset, value) in [(28, 1), (34, 64), (36, 72), (38, 76), (50, 4), (52, 1)] {
        put_word(&mut module, 64 + offset, value);
    }
    module[64 + 54] = 1;
    put_word(&mut module, 128, 10);
    put_word(&mut module, 130, (SIZE + 7) as u16);
    put_word(&mut module, 136, 4);
    put_word(&mut module, 138, 200);
    module[160..160 + SIZE].copy_from_slice(&template());
    let dialog = DialogTemplate::from_module(&module, 200).unwrap().unwrap();
    assert_eq!(dialog.items().count(), 4);
    assert!(DialogTemplate::from_module(&module, 201).unwrap().is_none());
}

#[test]
fn rejects_truncated_trees_and_payload_inside_item_records() {
    let raw = template();
    for length in 0..raw.len() {
        assert!(DialogTemplate::parse(&raw[..length]).is_err());
    }
    for (field, invalid) in [(6, 4), (10, 4), (14 + 2, 20), (14 + 30 + 6, 14), (14 + 30 + 10, SIZE as u16), (14 + 28, 25)] {
        let mut malformed = raw;
        put_word(&mut malformed, field, invalid);
        assert!(DialogTemplate::parse(&malformed).is_err(), "accepted invalid field at {field}");
    }
}
