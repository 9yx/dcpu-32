use dcpu32_win_user::{resources::Resources, *};

#[test]
#[ignore = "requires the extracted CompuData OEM Disk02 USER.EXE"]
fn original_modal_populates_twenty_entries_and_rotates_until_list_has_focus() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/windows-1.01-compudata/disks/Disk02/USER.EXE");
    let bytes = std::fs::read(path).unwrap();
    let module = Resources::parse(&bytes).unwrap();
    let units = DialogUnits::new(8, 14).unwrap();
    let mut user = User::new(720, 348);
    let clock = std::cell::Cell::new(0);
    let inspect = |user: &mut User| -> Result<bool, Error> {
        let dialog = user.get_active_window().unwrap();
        let list = user.get_dlg_item(dialog, 100)?.unwrap();
        let mut text = [0; 32];
        let mut payload = Vec::new();
        for (id, length) in [(IDOK, 9), (101, 15)] {
            assert_eq!(user.get_dlg_item_text(dialog, id, &mut text)?, length);
            payload.extend_from_slice(&text[..=length as usize]);
        }
        assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0)?, 20);
        for index in 0..20 {
            let length = user.get_listbox_text(list, index, &mut text)?;
            payload.extend_from_slice(&text[..=length as usize]);
        }
        // FNV-1a of the original decoded resource up to, but excluding, its EOF byte.
        let checksum = payload.iter().fold(0x811c9dc5u32, |hash, &byte| {
            (hash ^ u32::from(byte)).wrapping_mul(0x01000193)
        });
        assert_eq!(checksum, 0xe5c2f374);
        let mut last = [0; 32];
        user.get_listbox_text(list, 19, &mut last)?;
        user.set_focus(user.get_dlg_item(dialog, IDOK)?)?;
        let next_tick = || clock.get() + 1000;
        let filter = MessageFilter {
            window: Some(dialog),
            range: Some((WM_TIMER, WM_TIMER)),
        };
        user.advance_time(next_tick() - 1)?;
        assert!(user.peek_message(filter, false).is_none());
        clock.set(next_tick());
        user.advance_time(clock.get())?;
        let tick = user.peek_message(filter, true).unwrap();
        assert_eq!((tick.window, tick.wparam), (Some(dialog), 1));
        user.dispatch_message(tick)?;
        let mut first = [0; 32];
        user.get_listbox_text(list, 0, &mut first)?;
        assert_eq!(first, last);
        user.set_focus(Some(list))?;
        clock.set(next_tick());
        user.advance_time(clock.get())?;
        let tick = user.peek_message(filter, true).unwrap();
        user.dispatch_message(tick)?;
        user.get_listbox_text(list, 0, &mut first)?;
        assert_eq!(first, last);
        assert_eq!(
            user.credits_dialog(&module, units, |_| Ok::<_, Error>(false), |_, _| Ok(())),
            Ok(None)
        );
        for key in [0x1b, 0x12, 0x10, 0x0d] {
            user.post_key(key, true)?;
        }
        assert!(!user.take_credits_request());
        for key in [0x0d, 0x10, 0x12, 0x1b] {
            user.post_key(key, false)?;
        }
        let command = if clock.get() == 2000 { IDOK } else { IDCANCEL };
        user.send_message(dialog, WM_COMMAND, command, 0)?;
        Ok(true)
    };
    for _ in 0..2 {
        assert_eq!(
            user.credits_dialog(&module, units, inspect, |user, _| inspect(user).map(|_| ())),
            Ok(Some(1))
        );
    }
}

#[test]
fn hardware_chord_uses_current_down_bits_and_survives_release_before_dispatch() {
    let keys = [0x1b, 0x12, 0x10, 0x0d];
    let mut user = User::new(720, 348);
    for last in keys {
        for &key in keys.iter().filter(|&&key| key != last) {
            user.post_key(key, true).unwrap();
            assert!(!user.take_credits_request());
        }
        user.post_key(last, true).unwrap();
        user.post_key(last, false).unwrap();
        assert!(user.take_credits_request());
        assert!(!user.take_credits_request());
        for key in keys {
            user.post_key(key, false).unwrap();
        }
    }
    for key in keys {
        user.post_message(Message::application(WM_KEYDOWN, key, 0)).unwrap();
    }
    assert!(!user.take_credits_request());
}
