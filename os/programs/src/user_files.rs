//! Access USER files and directories through the guest's POSIX namespace.
mod directory;
mod comm;
pub use comm::PosixCommDevice;
mod clipboard;
mod clipboard_bitmap;
mod clipboard_metafile;
mod clipboard_paint;
mod window_session;
pub(crate) use window_session::write_window_identity;
#[cfg(target_arch = "dcpu32")]
mod sent_messages;

use crate::io::read_bounded;
use dcpu32_user::{
    close,
    ninep::{clipboard_name_request, FIRST_CLIPBOARD_NAME, MESSAGE_CONTROL_PATH, MESSAGE_NAME_MAX, OEM_MESSAGE_BEEP, PROPERTY_ATOM_LOOKUP_PREFIX, SPEAKER_PATH},
    open, read, time::{nanosleep, Timespec}, write, EINTR, EINVAL, EIO, O_CLOEXEC, O_RDONLY, O_RDWR, O_WRONLY,
};
use dcpu32_win_user::resources::{InvalidResource, ModuleIdentity, Resources};
use dcpu32_win_user::{Error as UserError, PropertyKey, User, WindowHandle};

pub use directory::PosixDirectory;
pub use dcpu32_user::ninep::CF_OWNERDISPLAY;
pub use clipboard::{
    edit_clipboard,
    change_clipboard_chain, clipboard_display_name, count_clipboard_formats, get_clipboard_owner, get_clipboard_viewer,
    get_clipboard_viewer_successor,
    open_clipboard, resize_clipboard_display, scroll_clipboard_display, set_clipboard_display_name, set_clipboard_viewer,
    set_rendered_clipboard_data, OpenClipboard,
};
pub use clipboard_bitmap::{set_rendered_clipboard_bitmap, CF_BITMAP, CF_DSPBITMAP};
pub use clipboard_metafile::{
    set_rendered_clipboard_metafile, MetafilePicture, CF_DSPMETAFILEPICT, CF_METAFILEPICT,
};
pub use clipboard_paint::{paint_clipboard_display, submit_clipboard_paint};
pub use window_session::{
    pointer_session,
    any_session_popup, enum_session_windows, find_session_window, find_session_window_by_class, session_layout_counts, system_menu_session,
    get_session_capture, get_session_caret_blink_time, get_session_caret_pos,
    get_session_double_click_time, get_session_system_modal, get_session_focus, post_app_message,
    get_session_modifier_scans, get_session_mouse_button_swap, swap_session_mouse_button,
    set_session_caret_blink_time, set_session_caret_blink_time_oem, set_session_double_click_time, set_session_system_modal, synchronize_session_timer, timer_session, transfer_session_system_modal,
    post_control_command, post_control_scroll, post_window_message, post_window_message_retail, posted_queue_session, receive_session_messages, window_session, yield_edit_input,
    SessionCaretBlinkSource, SessionKeyboardSource, SessionMessageSource,
};
#[cfg(target_arch = "dcpu32")]
/// CompuData OEM USER.117 enters the same send implementation as USER.111.
pub use sent_messages::send_window_message as send_app_message;
#[cfg(target_arch = "dcpu32")]
pub use sent_messages::{
    add_session_listbox_string, comp_update_rect_session_oem, enum_session_child_windows, enable_session_window, forward_clipboard_message, get_session_class_name, get_session_client_rect, get_session_parent, insert_session_listbox_string,
    get_session_edit_line, get_session_edit_rect, get_session_edit_selection, get_session_listbox_text, get_session_window_rect, get_session_window_text, get_session_window_text_length, replace_session_edit_selection, set_session_edit_rect, set_session_edit_selection, set_session_window_parent, set_session_window_text,
    invalidate_rect_session_oem, is_session_child, is_session_window,
    is_session_window_enabled, is_session_window_visible, negotiate_session_end, refresh_session_window_tree_oem, select_session_listbox_string, send_window_message, send_window_message_on_display, session_client_to_screen,
    session_dialog_box, session_screen_to_client, session_window_from_point, validate_rect_session_oem, SentMessageSource,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResourceFileError {
    Posix(u32),
    BufferTooSmall,
    InvalidFormat(InvalidResource),
}

pub fn load_resources<'a>(
    path: &[u8],
    storage: &'a mut [u8],
) -> Result<Resources<'a>, ResourceFileError> {
    let fd = open(path, O_RDONLY).map_err(ResourceFileError::Posix)?;
    let result = (|| {
        let length = read_bounded(fd, storage)
            .map_err(ResourceFileError::Posix)?
            .ok_or(ResourceFileError::BufferTooSmall)?;
        let stat = dcpu32_user::fstat(fd).map_err(ResourceFileError::Posix)?;
        let identity = ModuleIdentity {
            device: stat.st_dev,
            inode: stat.st_ino,
        };
        Ok((length, identity))
    })();
    let closed = close(fd).map_err(ResourceFileError::Posix);
    let (length, identity) = result.and_then(|value| closed.map(|()| value))?;
    Resources::parse(&storage[..length])
        .map(|resources| resources.with_module_identity(identity))
        .map_err(ResourceFileError::InvalidFormat)
}

/// Drop input accumulated on the console before restoring the graphical USER layer.
#[cfg(target_arch = "dcpu32")]
pub fn enable_console_oem_layer(
    user: &mut dcpu32_win_user::User,
    gdi: &mut dcpu32_gdi::Gdi<'_>,
    display: dcpu32_gdi::DcHandle,
    request: dcpu32_gdi::DeviceRequest<'_>,
    console: i32,
) -> Result<(), dcpu32_gdi::DeviceLifecycleError<u32>> {
    let mut flags = 0;
    user.enable_oem_layer(gdi, display, request, |activation| {
        dcpu32_user::tcflush(console, dcpu32_user::termios::TCIFLUSH)?;
        flags = crate::hgc::resume_device(activation)?;
        Ok(())
    })?;
    user.restore_oem_keyboard_state(flags);
    Ok(())
}

#[cfg(target_arch = "dcpu32")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExitWindowsError {
    User(dcpu32_win_user::Error),
    Display(dcpu32_gdi::DeviceLifecycleError<u32>),
}

/// End the display owner's graphical session and return its POSIX exit status.
///
/// Pass the owner's active Sysmem scanout collection. Once other applications agree,
/// shutdown takes the descriptor even if a cleanup operation fails.
#[cfg(target_arch = "dcpu32")]
pub fn exit_windows(
    user: &mut dcpu32_win_user::User,
    gdi: &mut dcpu32_gdi::Gdi<'_>,
    display: dcpu32_gdi::DcHandle,
    framebuffer: &mut Option<dcpu32_user::sysmem::Collection>,
    exit_option: u32,
    exit_status: i32,
) -> Result<Option<i32>, ExitWindowsError> {
    use dcpu32_gdi::DeviceLifecycleError::{Context, Driver};

    if framebuffer.is_none() {
        return Err(ExitWindowsError::Display(Driver(dcpu32_user::EBADF)));
    }
    if !negotiate_session_end(user).map_err(ExitWindowsError::User)? {
        return Ok(None);
    }

    let windows = user.destroy_task_windows().map_err(ExitWindowsError::User);
    let views = user.release_display_dcs(gdi, display).map_err(ExitWindowsError::User);
    let text_mode = gdi.death(display, crate::hgc::end_session).map_err(ExitWindowsError::Display);
    drop(framebuffer.take());
    let context = gdi.delete_dc(display).map_err(|error| ExitWindowsError::Display(Context(error)));

    windows.and(views).and(text_mode).and(context)?;
    Ok(Some(if exit_option == 0 { exit_status } else { 1 }))
}

/// Register an OEM byte string in the graphical session through POSIX.
pub fn register_window_message(name: &[u8]) -> Result<u32, u32> {
    register_atom(name)
}

/// Play the CompuData OEM speaker signal and wait for its nominal duration.
pub fn message_beep(_message_kind: u32) -> Result<(), u32> {
    let [first, second] = OEM_MESSAGE_BEEP;
    let mut packet = [0; 8];
    packet[..4].copy_from_slice(&first.to_le_bytes());
    packet[4..].copy_from_slice(&second.to_le_bytes());
    let fd = open(SPEAKER_PATH, O_WRONLY | O_CLOEXEC)?;
    let submitted = write(fd, &packet).and_then(|count| {
        if count == packet.len() { Ok(()) } else { Err(EIO) }
    });
    submitted.and(close(fd))?;

    let duration_ms = (first >> 16) + (second >> 16);
    let mut left = Timespec::new(0, (duration_ms * 1_000_000) as i32);
    loop {
        match nanosleep(left, Some(&mut left)) {
            Err(EINTR) => continue,
            result => return result,
        }
    }
}

/// Register a clipboard format in the same session atom table as window messages.
pub fn register_clipboard_format(name: &[u8]) -> Result<u32, u32> {
    register_atom(name)
}

/// Copy the registered name and a terminating NUL when the format has a name.
/// The return count excludes the terminator, including for a truncated name.
pub fn get_clipboard_format_name(format: u32, output: &mut [u8]) -> Result<u32, u32> {
    if output.is_empty() || !(FIRST_CLIPBOARD_NAME..=0xffff).contains(&format) {
        return Ok(0);
    }
    let available = (output.len() - 1).min(MESSAGE_NAME_MAX);
    let length = read_session_atom_name(format, &mut output[..available])?;
    output[length] = 0;
    Ok(length as u32)
}

/// Set a property by its integer atom or a registered graphical-session atom.
pub fn set_window_prop_atom(
    user: &mut User, window: WindowHandle, atom: u32, value: u32,
) -> Result<(), UserError> {
    with_property_atom(user.is_window(window), atom, |key| user.set_prop(window, key, value))?
        .ok_or(UserError::InvalidParameter)
}

/// Look up a property by its integer atom or a registered graphical-session atom.
pub fn get_window_prop_atom(
    user: &User, window: WindowHandle, atom: u32,
) -> Result<Option<u32>, UserError> {
    with_property_atom(user.is_window(window), atom, |key| user.get_prop(window, key))
        .map(Option::flatten)
}

/// Remove a property by its integer atom or a registered graphical-session atom.
pub fn remove_window_prop_atom(
    user: &mut User, window: WindowHandle, atom: u32,
) -> Result<Option<u32>, UserError> {
    with_property_atom(user.is_window(window), atom, |key| user.remove_prop(window, key))
        .map(Option::flatten)
}

fn with_property_atom<T>(
    valid_window: bool, atom: u32, apply: impl FnOnce(PropertyKey<'_>) -> Result<T, UserError>,
) -> Result<Option<T>, UserError> {
    if !valid_window {
        return Err(UserError::InvalidWindow);
    }
    match atom {
        1..=FIRST_CLIPBOARD_NAME => apply(PropertyKey::IntegerAtom(atom)).map(Some),
        0xc000..=0xffff => {
            let mut name = [0; MESSAGE_NAME_MAX];
            let length = read_session_atom_name(atom, &mut name).map_err(UserError::WindowSession)?;
            if length == 0 {
                return Ok(None);
            }
            apply(PropertyKey::Name(&name[..length])).map(Some)
        }
        _ => Err(UserError::InvalidParameter),
    }
}

/// Enumerate property values using the CompuData USER.27 callback name lookup.
pub fn enum_window_props_compudata(
    user: &mut User,
    window: WindowHandle,
    visit: impl FnMut(&mut User, WindowHandle, &[u8], u32) -> i32,
) -> Result<i32, UserError> {
    user.enum_props_compudata(window, |atom, output| {
        read_session_atom_name(atom, output).map_err(UserError::WindowSession)
    }, visit)
}

fn read_session_atom_name(atom: u32, output: &mut [u8]) -> Result<usize, u32> {
    atom_request(&clipboard_name_request(atom), |fd| read_reply(fd, output))
}

/// Find the session atom of an existing named window property or registered name.
pub fn find_window_property_atom(name: &[u8]) -> Result<Option<u32>, u32> {
    validate_atom_name(name)?;
    const PREFIX_LEN: usize = PROPERTY_ATOM_LOOKUP_PREFIX.len();
    let mut packet = [0; PREFIX_LEN + MESSAGE_NAME_MAX];
    packet[..PREFIX_LEN].copy_from_slice(&PROPERTY_ATOM_LOOKUP_PREFIX);
    packet[PREFIX_LEN..PREFIX_LEN + name.len()].copy_from_slice(name);
    let id = read_atom_id(&packet[..PREFIX_LEN + name.len()])?;
    Ok((id != 0).then_some(id))
}

fn register_atom(name: &[u8]) -> Result<u32, u32> {
    validate_atom_name(name)?;
    read_atom_id(name)
}

fn validate_atom_name(name: &[u8]) -> Result<(), u32> {
    if name.is_empty() || name.len() > MESSAGE_NAME_MAX || name.contains(&0) {
        return Err(EINVAL);
    }
    Ok(())
}

fn read_atom_id(request: &[u8]) -> Result<u32, u32> {
    atom_request(request, |fd| {
        let mut id = [0; 4];
        if read_reply(fd, &mut id)? != id.len() {
            return Err(EIO);
        }
        Ok(u32::from_le_bytes(id))
    })
}

fn atom_request<T>(request: &[u8], read_reply: impl FnOnce(i32) -> Result<T, u32>) -> Result<T, u32> {
    let fd = open(MESSAGE_CONTROL_PATH, O_RDWR)?;
    let result = (|| {
        if write(fd, request)? != request.len() {
            return Err(EIO);
        }
        read_reply(fd)
    })();
    let closed = close(fd);
    result.and_then(|value| closed.map(|()| value))
}

fn read_reply(fd: i32, output: &mut [u8]) -> Result<usize, u32> {
    let mut used = 0;
    while used < output.len() {
        let count = read(fd, &mut output[used..])?;
        if count == 0 {
            break;
        }
        used += count;
    }
    Ok(used)
}
