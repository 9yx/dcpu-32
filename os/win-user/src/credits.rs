//! CompuData OEM's private credits dialog (USER.432 and USER.477).
use crate::{
    load_dialog_template,
    resources::{ResourceId, Resources},
    windows::WS_VISIBLE,
    DialogBoxError, DialogSpec, DialogUnits, Error, Message, User, WindowHandle, IDCANCEL, IDOK,
    LB_GETCOUNT, MAX_TITLE_BYTES, WM_COMMAND, WM_INITDIALOG, WM_TIMER,
};

const RESOURCE: ResourceId<'static> = ResourceId::Number(1);
const LIST: u32 = 100;

impl User {
    /// Consume the OEM shortcut sampled by physical input, even if a key has since been released.
    pub fn take_credits_request(&mut self) -> bool {
        core::mem::take(&mut self.credits_requested)
    }

    /// Open dialog 1 from the USER module provided by the caller.
    pub fn credits_dialog<E>(
        &mut self,
        module: &Resources<'_>,
        units: DialogUnits,
        mut wait: impl FnMut(&mut Self) -> Result<bool, E>,
        mut dispatch: impl FnMut(&mut Self, Message) -> Result<(), E>,
    ) -> Result<Option<i32>, DialogBoxError<E>> {
        if self.credits_open {
            return Ok(None);
        }
        let template = load_dialog_template(module, RESOURCE)
            .map_err(|_| Error::InvalidResource)?
            .ok_or(Error::InvalidResource)?;
        let bitmap = module
            .find(ResourceId::Number(2), RESOURCE)
            .map_err(|_| Error::InvalidResource)?
            .ok_or(Error::InvalidResource)?;
        self.credits_open = true;
        let result = self.run_modal(
            None,
            None,
            false,
            |user| {
                let spec = DialogSpec {
                    owner: None,
                    units,
                    procedure: Some(credits_proc),
                };
                let dialog = user.build_dialog(module, template, spec, None)?;
                let mut populate = || {
                    let list = user
                        .get_dlg_item(dialog, LIST)?
                        .ok_or(Error::InvalidResource)?;
                    credits_strings(bitmap, |index, text| match index {
                        0 => user.set_dlg_item_text(dialog, IDOK, text),
                        1 => user.set_dlg_item_text(dialog, 101, text),
                        _ => user.add_listbox_string(list, text).map(|_| ()),
                    })?;
                    user.set_timer(dialog, 1, 1000)
                };
                if let Err(error) = populate() {
                    user.destroy_window(dialog)?;
                    return Err(error);
                }
                Ok((dialog, template.style & WS_VISIBLE != 0))
            },
            &mut wait,
            &mut dispatch,
        );
        self.credits_open = false;
        result
    }
}

fn credits_strings(
    bitmap: &[u8],
    mut emit: impl FnMut(usize, &[u8]) -> Result<(), Error>,
) -> Result<(), Error> {
    let mut key = 0x4d;
    let mut line = [0; MAX_TITLE_BYTES];
    let (mut length, mut index) = (0, 0);
    for &byte in bitmap.get(32..).ok_or(Error::InvalidResource)? {
        let plain = byte ^ key;
        key = byte;
        match plain {
            0x1a if length == 0 && index >= 2 => return Ok(()),
            0x1a => return Err(Error::InvalidResource),
            0 => {
                emit(index, &line[..length])?;
                length = 0;
                index += 1;
            }
            _ => {
                *line.get_mut(length).ok_or(Error::Capacity)? = plain;
                length += 1;
            }
        }
    }
    Err(Error::InvalidResource)
}

fn credits_proc(user: &mut User, message: Message) -> i32 {
    let Some(dialog) = message.window else {
        return 0;
    };
    match message.id {
        WM_INITDIALOG => 1,
        WM_COMMAND => {
            if matches!(message.wparam, IDOK | IDCANCEL) {
                let _ = user.kill_timer(dialog, 1);
                let _ = user.end_dialog(dialog, 1);
            }
            1
        }
        WM_TIMER => {
            if let Ok(Some(list)) = user.get_dlg_item(dialog, LIST) {
                if user.get_focus() != Some(list) {
                    let _ = rotate(user, list);
                }
            }
            1
        }
        _ => 0,
    }
}

fn rotate(user: &mut User, list: WindowHandle) -> Result<(), Error> {
    let count = user.send_message(list, LB_GETCOUNT, 0, 0)?;
    if count > 0 {
        let last = (count - 1) as u32;
        let mut text = [0; MAX_TITLE_BYTES + 1];
        let length = user.get_listbox_text(list, last, &mut text)?;
        user.delete_listbox_string(list, last)?;
        user.insert_listbox_string(list, Some(0), &text[..length as usize])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credits_payload_requires_two_terminated_captions_and_an_end_marker() {
        let read = |plain: &[u8]| {
            let mut bitmap = [0; 128];
            let mut key = 0x4d;
            for (dest, &byte) in bitmap[32..].iter_mut().zip(plain) {
                key ^= byte;
                *dest = key;
            }
            let mut count = 0;
            credits_strings(&bitmap[..32 + plain.len()], |_, _| {
                count += 1;
                Ok(())
            })
            .map(|()| count)
        };
        assert_eq!(read(b"A\0B\0\x1aNE padding"), Ok(2));
        for invalid in [&b"A\0\x1a"[..], b"A\0B\0C\x1a", b"A\0B\0"] {
            assert_eq!(read(invalid), Err(Error::InvalidResource));
        }
    }
}
