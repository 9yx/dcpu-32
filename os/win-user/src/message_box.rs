use dcpu32_gdi::{BackgroundMode, DcHandle, Gdi};

use crate::{
    control_color::ControlPaint, dialog::Dialog, draw_text, rects::frame_edges,
    text_layout::wrapped_line_count, ButtonKind, ButtonSpec, ClassHandle, DialogBoxError,
    DialogUnits, Error, Message, Name, Paint, Rect, TextAlignment, TextFormat, TextVertical,
    User, WindowHandle, BN_CLICKED, IDCANCEL, IDOK, WM_CLOSE, WM_COMMAND, WM_INITDIALOG,
};

pub const MB_OK: u32 = 0x0000;
pub const MB_OKCANCEL: u32 = 0x0001;
pub const MB_ABORTRETRYIGNORE: u32 = 0x0002;
pub const MB_YESNOCANCEL: u32 = 0x0003;
pub const MB_YESNO: u32 = 0x0004;
pub const MB_RETRYCANCEL: u32 = 0x0005;
pub const MB_ICONHAND: u32 = 0x0010;
pub const MB_ICONQUESTION: u32 = 0x0020;
pub const MB_ICONEXCLAMATION: u32 = 0x0030;
pub const MB_ICONASTERISK: u32 = 0x0040;
pub const MB_DEFBUTTON1: u32 = 0x0000;
pub const MB_DEFBUTTON2: u32 = 0x0100;
pub const MB_DEFBUTTON3: u32 = 0x0200;
pub const MB_APPLMODAL: u32 = 0x0000;
pub const MB_SYSTEMMODAL: u32 = 0x1000;
pub const IDABORT: u32 = 3;
pub const IDRETRY: u32 = 4;
pub const IDIGNORE: u32 = 5;
pub const IDYES: u32 = 6;
pub const IDNO: u32 = 7;
pub const MAX_MESSAGE_BOX_TEXT_BYTES: usize = 512;

const BUTTONS: [&[u32]; 6] = [
    &[IDOK],
    &[IDOK, IDCANCEL],
    &[IDABORT, IDRETRY, IDIGNORE],
    &[IDYES, IDNO, IDCANCEL],
    &[IDYES, IDNO],
    &[IDRETRY, IDCANCEL],
];
const LABELS: [&[u8]; 7] = [
    b"OK", b"Cancel", b"Abort", b"Retry", b"Ignore", b"Yes", b"No",
];
const MARGIN: i32 = 10;
const GAP: i32 = 8;
const ICON_SIZE: i32 = 24;

#[derive(Clone, Copy)]
pub struct MessageBoxSpec<'a> {
    pub owner: Option<WindowHandle>,
    pub text: &'a [u8],
    pub caption: Option<&'a [u8]>,
    pub style: u32,
}

#[derive(Clone, Copy)]
enum Icon {
    Hand,
    Symbol(&'static [u8]),
}

pub(crate) struct MessageBox {
    text: Name<MAX_MESSAGE_BOX_TEXT_BYTES>,
    title_area: Rect,
    text_area: Rect,
    icon: Option<Icon>,
    pub(crate) default_button: u32,
}

impl User {
    /// Display a modal prompt on this USER desktop. System modality is local
    /// to this USER instance until a shared graphical session is available.
    /// `None` is returned when the input port closes or WM_QUIT is pending.
    pub fn message_box<E>(
        &mut self,
        spec: MessageBoxSpec<'_>,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        mut wait: impl FnMut(&mut Self) -> Result<bool, E>,
        mut dispatch: impl FnMut(&mut Self, &mut Gdi<'_>, Message) -> Result<(), E>,
    ) -> Result<Option<i32>, DialogBoxError<E>> {
        if let Some(owner) = spec.owner {
            self.check_application_window(owner)?;
        }
        if spec.style & !0x1fff != 0 {
            return Err(Error::InvalidParameter.into());
        }
        let ids = *BUTTONS
            .get((spec.style & 0x000f) as usize)
            .ok_or(Error::InvalidParameter)?;
        let icon = match spec.style & 0x00f0 {
            0 => None,
            MB_ICONHAND => Some(Icon::Hand),
            MB_ICONQUESTION => Some(Icon::Symbol(b"?")),
            MB_ICONEXCLAMATION => Some(Icon::Symbol(b"!")),
            MB_ICONASTERISK => Some(Icon::Symbol(b"*")),
            _ => return Err(Error::InvalidParameter.into()),
        };
        let default = match spec.style & 0x0f00 {
            MB_DEFBUTTON1 => 0,
            MB_DEFBUTTON2 => 1,
            MB_DEFBUTTON3 => 2,
            _ => return Err(Error::InvalidParameter.into()),
        };
        let default_button = ids.get(default).copied().unwrap_or(ids[0]);
        let title = Name::new(spec.caption.unwrap_or(b"Error!"))?;
        let text = Name::new(spec.text)?;
        let desktop = self.get_client_rect(WindowHandle::DESKTOP)?;
        let units = DialogUnits::from_dc(gdi, dc)?;
        let (bounds, button_rect, box_) = measure(
            gdi,
            dc,
            desktop,
            ids,
            title.as_bytes(),
            text,
            icon,
            default_button,
        )?;
        let result = self.run_modal(
            spec.owner,
            None,
            spec.style & MB_SYSTEMMODAL != 0,
            |user| {
                let window = user.insert_window(
                    Some(ClassHandle::DIALOG),
                    WindowHandle::DESKTOP,
                    bounds,
                    title,
                )?;
                {
                    let node = user.window_mut(window)?;
                    node.owner = spec.owner;
                    node.popup = true;
                    node.message_box = Some(box_);
                }
                user.initialize_window_creation(window, None, title.as_bytes(), true, 0)?;
                user.window_mut(window)?.dialog = Some(Dialog::new(units, Some(message_box_window_proc)));
                if let Err(error) =
                    user.create_message_box_buttons(window, ids, button_rect, default_button)
                {
                    user.destroy_window(window)?;
                    return Err(error);
                }
                Ok((window, true))
            },
            &mut wait,
            &mut |user, message| dispatch(user, gdi, message),
        )?;
        if result.is_some() {
            if let Some(owner) = spec.owner.filter(|&owner| {
                self.is_window_content_displayed(owner)
                    && self.is_input_enabled(owner)
                    && !self.is_iconic(owner)
            }) {
                if !self.window(owner)?.is_child_window() {
                    self.set_active_window(Some(owner))?;
                }
                if self.is_window_content_displayed(owner) && self.is_input_enabled(owner) {
                    self.set_focus(Some(owner))?;
                }
            }
        }
        Ok(result)
    }

    fn create_message_box_buttons(
        &mut self,
        window: WindowHandle,
        ids: &[u32],
        rect: Rect,
        default_button: u32,
    ) -> Result<(), Error> {
        let step = rect.right - rect.left + GAP;
        for (index, &id) in ids.iter().enumerate() {
            let offset = (index as i32) * step;
            let button = self.create_button(ButtonSpec {
                parent: window,
                rect: Rect::new(
                    rect.left + offset,
                    rect.top,
                    rect.right + offset,
                    rect.bottom,
                ),
                text: LABELS[id as usize - 1],
                visible: true,
                id,
                kind: if id == default_button {
                    ButtonKind::DefaultPush
                } else {
                    ButtonKind::Push
                },
            })?;
            self.set_dialog_navigation(button, true, id == ids[0])?;
        }
        Ok(())
    }

    pub(crate) fn render_message_box(
        &self,
        window: WindowHandle,
        bounds: Rect,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        colors: ControlPaint,
        paint: &Paint,
    ) -> Result<(), dcpu32_gdi::Error> {
        let node = self.window(window).unwrap();
        let box_ = node.message_box.as_ref().unwrap();
        if paint.erase_background {
            colors.erase(gdi, dc, paint.rect)?;
        }
        for edge in frame_edges(bounds) {
            gdi.fill_solid_rect(dc, edge, colors.text)?;
        }
        gdi.fill_solid_rect(dc, box_.title_area, colors.text)?;
        gdi.set_background_mode(dc, BackgroundMode::Transparent)?;
        gdi.set_text_color(dc, colors.background)?;
        let single_line = TextFormat {
            single_line: true,
            horizontal: TextAlignment::Center,
            vertical: TextVertical::Center,
            ..TextFormat::default()
        };
        draw_text(gdi, dc, box_.title_area, self.caption_name(node).as_bytes(), single_line)?;
        gdi.set_text_color(dc, colors.text)?;
        if let Some(icon) = box_.icon {
            let top = box_.text_area.top;
            let icon_area = Rect::new(MARGIN, top, MARGIN + ICON_SIZE, top + ICON_SIZE);
            for edge in frame_edges(icon_area) {
                gdi.fill_solid_rect(dc, edge, colors.text)?;
            }
            match icon {
                Icon::Symbol(symbol) => draw_text(gdi, dc, icon_area, symbol, single_line)?,
                Icon::Hand => {
                    for (x, y, width, height) in [
                        (6, 12, 4, 5),
                        (8, 6, 2, 13),
                        (11, 4, 2, 16),
                        (14, 5, 2, 15),
                        (17, 8, 2, 10),
                        (10, 12, 8, 8),
                    ] {
                        gdi.fill_solid_rect(
                            dc,
                            Rect::new(
                                MARGIN + x,
                                top + y,
                                MARGIN + x + width,
                                top + y + height,
                            ),
                            colors.text,
                        )?;
                    }
                }
            }
        }
        draw_text(
            gdi,
            dc,
            box_.text_area,
            box_.text.as_bytes(),
            TextFormat {
                word_break: true,
                ..TextFormat::default()
            },
        )
    }
}

fn message_box_window_proc(user: &mut User, message: Message) -> i32 {
    let Some(window) = message.window else {
        return 0;
    };
    match message.id {
        WM_INITDIALOG => {
            let default = user
                .window(window)
                .unwrap()
                .message_box
                .as_ref()
                .unwrap()
                .default_button;
            if let Ok(Some(button)) = user.get_dlg_item(window, default) {
                let _ = user.set_focus(Some(button));
            }
            return 0;
        }
        WM_CLOSE | WM_COMMAND if message.id == WM_CLOSE || message.lparam == BN_CLICKED => {
            let command = if message.id == WM_CLOSE {
                IDCANCEL
            } else {
                message.wparam
            };
            if user
                .get_dlg_item(window, command)
                .is_ok_and(|button| button.is_some())
            {
                let _ = user.end_dialog(window, command as i32);
            }
            return 1;
        }
        _ => {}
    }
    0
}

fn measure(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    desktop: Rect,
    ids: &[u32],
    title: &[u8],
    text: Name<MAX_MESSAGE_BOX_TEXT_BYTES>,
    icon: Option<Icon>,
    default_button: u32,
) -> Result<(Rect, Rect, MessageBox), Error> {
    let metrics = gdi.text_metrics(dc)?;
    let line = i64::from(metrics.height.max(1));
    let mut label_width = 0;
    for &id in ids {
        label_width = label_width.max(gdi.text_extent(dc, LABELS[id as usize - 1])?.x);
    }
    let button_width = i64::from(label_width) + 24;
    let count = ids.len() as i64;
    let row_width = count * button_width + (count - 1) * i64::from(GAP);
    let title_width = i64::from(gdi.text_extent(dc, title)?.x);
    let icon_offset = if icon.is_some() { ICON_SIZE + GAP } else { 0 };
    let width = (i64::from(desktop.right) * 2 / 3)
        .max(row_width + i64::from(2 * MARGIN))
        .max(title_width + i64::from(2 * MARGIN))
        .max(i64::from(2 * MARGIN + icon_offset + 1));
    if width > i64::from(desktop.right) {
        return Err(Error::Capacity);
    }
    let width = width as i32;
    let text_left = MARGIN + icon_offset;
    let text_right = width - MARGIN;
    let lines = wrapped_line_count(gdi, dc, text.as_bytes(), text_right - text_left)?
        .ok_or(Error::Capacity)?;
    let title_height = line + 4;
    let body = (line * i64::from(lines)).max(if icon.is_some() {
        i64::from(ICON_SIZE)
    } else {
        0
    });
    let button_top = title_height + body + i64::from(2 * MARGIN);
    let button_bottom = button_top + line + 10;
    let height = button_bottom + i64::from(MARGIN);
    if height > i64::from(desktop.bottom) {
        return Err(Error::Capacity);
    }
    let height = height as i32;
    let x = (desktop.right - width) / 2;
    let y = (desktop.bottom - height) / 2;
    let bounds = Rect::new(x, y, x + width, y + height);
    let button_left = (i64::from(width) - row_width) / 2;
    let button_rect = Rect::new(
        button_left as i32,
        button_top as i32,
        (button_left + button_width) as i32,
        button_bottom as i32,
    );
    Ok((
        bounds,
        button_rect,
        MessageBox {
            text,
            title_area: Rect::new(1, 1, width - 1, title_height as i32),
            text_area: Rect::new(
                text_left,
                title_height as i32 + MARGIN,
                text_right,
                button_top as i32 - MARGIN,
            ),
            icon,
            default_button,
        },
    ))
}
