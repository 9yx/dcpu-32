use dcpu32_gdi::{DcHandle, Gdi};
use dcpu32_user::{
    close, getpid, open, read, write,
    ninep::{
        SessionMessage, CLIPBOARD_EMPTY_FINISH, CLIPBOARD_EMPTY_START, USER_CALL_BYTES,
        USER_CLIPBOARD_PAINT_MAX, USER_CLIPBOARD_PAINT_RESULT_BYTES,
        USER_CLIPBOARD_RECT_BYTES, USER_MESSAGE_BYTES,
        USER_REPLY_BYTES, USER_RESULT_BYTES, USER_SEND_PATH, USER_TOP_LEVEL_SNAPSHOT_BYTES,
        USER_VIEWER_SEND_BYTES,
        USER_CLIENT_TO_SCREEN, USER_ENABLE_WINDOW, USER_SUSPEND_DIALOG_OWNER, USER_RESTORE_DIALOG_OWNER, USER_RECOVER_DIALOG_OWNER, USER_PREPARE_DIALOG_OWNER, USER_GET_CLASS_NAME, USER_GET_EDIT_LINE, USER_GET_LISTBOX_TEXT, USER_GET_WINDOW_TEXT, USER_GET_WINDOW_TEXT_LENGTH,
        USER_PARENT_CLIENT_CHANGED, USER_WINDOW_RECT_BYTES, USER_CLIENT_RECT_SCREEN, USER_QUERY_CLIENT_RECT, USER_QUERY_EDIT_RECT, USER_GET_EDIT_SELECTION, USER_REPLACE_EDIT_SELECTION, USER_SET_EDIT_RECT, USER_SET_EDIT_SELECTION, USER_SET_WINDOW_TEXT, USER_SET_WINDOW_TEXT_PREFIX,
        USER_SESSION_WINDOW_LIMIT, USER_DESTROY_ORPHANED_CHILD, USER_QUERY_FOREIGN_CHILD, USER_QUERY_SESSION_ANCESTOR, USER_QUERY_WINDOW_AT_POINT, USER_QUERY_WINDOW_CHILD, USER_QUERY_WINDOW_ENABLED,
        USER_QUERY_CHILDREN, USER_QUERY_WINDOW_EXISTS, USER_QUERY_WINDOW_PARENT, USER_PARENT_IDENTITY, USER_QUERY_WINDOW_RECT, USER_QUERY_WINDOW_VISIBILITY, USER_REFRESH_WINDOW_TREE, USER_QUERY_REFRESH_ROOT,
        USER_UPDATE_WINDOW, USER_UPDATE_FLAGS, USER_UPDATE_VALIDATE, USER_UPDATE_FRAME, USER_UPDATE_ERASE,
        USER_SCREEN_TO_CLIENT, USER_ADD_LISTBOX_STRING, USER_INSERT_LISTBOX_STRING, USER_SELECT_LISTBOX_STRING, USER_WINDOW_CLASS_BYTES, USER_CHILD_SLOTS, USER_WINDOW_TEXT_BYTES,
        USER_SCROLL_EDIT, USER_SCROLL_EDIT_VERTICAL, USER_SET_EDIT_REDRAW, USER_WINDOW_RELEASE, USER_WINDOW_RELEASE_BYTES,
    },
    poll::{poll, PollFd, POLLHUP, POLLIN},
    EAGAIN, EBADF, EINVAL, EIO, ENOENT, ENOSPC, EPERM, ESRCH, O_CLOEXEC, O_RDONLY, O_RDWR, O_WRONLY,
};
use dcpu32_win_user::{
    Error, Message, Point, Rect, SessionWindow, UpdateOptions, User, WindowHandle, WindowRelease, LB_DELETESTRING,
    LB_RESETCONTENT, LB_SETSEL, LB_SETCURSEL, MAX_EDIT_BYTES,
    WM_CHANGECBCHAIN, WM_DRAWCLIPBOARD, WM_ENDSESSION, WM_PAINTCLIPBOARD, WM_QUERYENDSESSION,
    WM_SIZECLIPBOARD, WM_USER,
};

const _: () = assert!(USER_WINDOW_TEXT_BYTES == MAX_EDIT_BYTES + 1);
const _: () = assert!(USER_SCROLL_EDIT == dcpu32_win_user::WM_HSCROLL);
const _: () = assert!(USER_SCROLL_EDIT_VERTICAL == dcpu32_win_user::WM_VSCROLL);
const _: () = assert!(USER_SET_EDIT_REDRAW == dcpu32_win_user::WM_SETREDRAW);

pub struct SentMessageSource {
    file: SendFile,
    process: u32,
}

impl SentMessageSource {
    pub fn open(user: &mut User) -> Result<Self, Error> {
        let process = user.session_window(WindowHandle::DESKTOP)?.process;
        Ok(Self { file: SendFile::open(O_RDONLY)?, process })
    }

    pub fn fd(&self) -> i32 {
        self.file.0
    }

    /// Check for an incoming call or session closure without waiting.
    pub fn is_ready(&self) -> Result<bool, Error> {
        let mut fds = [PollFd::new(self.fd(), POLLIN)];
        poll(&mut fds, 0).map_err(Error::WindowSession)?;
        match fds[0].revents {
            flags if flags & (POLLIN | POLLHUP) != 0 => Ok(true),
            0 => Ok(false),
            _ => Err(Error::WindowSession(EIO)),
        }
    }

    pub fn dispatch(&self, user: &mut User) -> Result<bool, Error> {
        self.dispatch_with_display(user, None)
    }

    /// Give an incoming EDIT scroll access to this process's desktop surface.
    pub fn dispatch_on_display(&self, user: &mut User, gdi: &mut Gdi<'_>, dc: DcHandle) -> Result<bool, Error> {
        self.dispatch_with_display(user, Some((gdi, dc)))
    }

    fn dispatch_with_display(
        &self, user: &mut User, display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<bool, Error> {
        match self.dispatch_call(user, display) {
            Err(Error::WindowSession(EBADF)) => {
                let desktop = match user.session_window(WindowHandle::DESKTOP) {
                    Err(Error::Unsupported) => return Ok(false),
                    identity => identity?,
                };
                match is_session_window(user, desktop) {
                    Ok(false) | Err(Error::WindowSession(ENOENT)) => {
                        user.detach_window_session()?;
                        Ok(false)
                    }
                    Ok(true) => Err(Error::WindowSession(EBADF)),
                    Err(error) => Err(error),
                }
            }
            result => result,
        }
    }

    fn dispatch_call(
        &self, user: &mut User, display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<bool, Error> {
        if getpid().map_err(Error::WindowSession)? != self.process {
            return Err(Error::WindowSession(EPERM));
        }
        let mut bytes = [0; USER_CALL_BYTES + MAX_EDIT_BYTES];
        let length = match read(self.file.0, &mut bytes) {
            Err(EAGAIN) => return Ok(false),
            result => result.map_err(Error::WindowSession)?,
        };
        let (token, payload) = bytes[..length].split_at_checked(4).ok_or(Error::WindowSession(EIO))?;
        let token = u32::from_le_bytes(token.try_into().unwrap());
        if token == 0 && payload.len() == USER_MESSAGE_BYTES + USER_WINDOW_RECT_BYTES {
            let (header, bounds) = payload.split_at(USER_MESSAGE_BYTES);
            let header = SessionMessage::from_bytes(header.try_into().unwrap());
            if header.id != USER_PARENT_CLIENT_CHANGED || header.process != self.process {
                return Err(Error::WindowSession(EIO));
            }
            let target = SessionWindow { process: header.process, id: header.window };
            if let Ok(child) = user.session_handle(target) {
                let [left, top, right, bottom] = core::array::from_fn(|i| {
                    i32::from_le_bytes(bounds[i * 4..i * 4 + 4].try_into().unwrap())
                });
                let parent = SessionWindow { process: header.lparam as u32, id: header.wparam };
                user.update_session_parent_client(child, parent, Rect::new(left, top, right, bottom))?;
            }
            return Ok(true);
        }
        let (target, message) = decode_message(self.process, payload)?;
        use dcpu32_user::ninep::{USER_POPUP_OWNER_CLOSED, USER_POPUP_OWNER_OPENED};
        if token == 0 && matches!(message.id, USER_POPUP_OWNER_CLOSED | USER_POPUP_OWNER_OPENED) {
            if let Ok(popup) = user.session_handle(target) {
                let owner = SessionWindow { process: message.lparam as u32, id: message.wparam };
                user.notify_foreign_popup_owner(popup, owner, message.id == USER_POPUP_OWNER_OPENED);
            }
            return Ok(true);
        }
        if token == 0 && message.id == USER_RECOVER_DIALOG_OWNER {
            if let Ok(owner) = user.session_handle(target) {
                user.enable_window(owner, true)?;
                restore_dialog_owner_input(user, target, message.wparam, message.lparam != 0)?;
            }
            return Ok(true);
        }
        if token == 0 && message.id == USER_DESTROY_ORPHANED_CHILD {
            if let Ok(child) = user.session_handle(target) {
                // A new parent can be attached after the server prepared the notice.
                if get_session_parent(user, target)?.is_none() {
                    user.destroy_window(child)?;
                }
            }
            return Ok(true);
        }
        if matches!(message.id, dcpu32_win_user::EM_SETFONT | dcpu32_win_user::EM_SETSEL)
            && user.session_handle(target).and_then(|window| user.get_edit_rect(window)).is_ok()
        {
            if let Some((gdi, dc)) = display {
                user.dispatch_sent_message_on_display(target, message, token, send_reply, gdi, dc)?;
                return Ok(true);
            }
        }
        if matches!(message.id, LB_DELETESTRING | LB_RESETCONTENT | LB_SETSEL | LB_SETCURSEL)
            && user.session_handle(target).and_then(|window| user.get_class_name(window)) == Ok(&b"LISTBOX"[..])
        {
            if let Some((gdi, dc)) = display {
                user.dispatch_sent_message_on_display(target, message, token, send_reply, gdi, dc)?;
                return Ok(true);
            }
        }
        if matches!(message.id, USER_SCROLL_EDIT | USER_SCROLL_EDIT_VERTICAL | USER_SET_EDIT_REDRAW) {
            let check = user.session_handle(target).and_then(|window| {
                if matches!(message.id, USER_SCROLL_EDIT_VERTICAL | USER_SET_EDIT_REDRAW)
                    && user.get_class_name(window)? == b"LISTBOX"
                {
                    return Ok(());
                }
                user.get_edit_rect(window)?;
                if message.id == USER_SCROLL_EDIT_VERTICAL
                    && user.get_window_long(window, dcpu32_win_user::GWL_STYLE)? & dcpu32_win_user::ES_MULTILINE == 0
                {
                    return Err(Error::InvalidParameter);
                }
                Ok(())
            });
            if let Err(error) = check {
                send_reply(token, Err(error))?;
                return Ok(true);
            }
            if let Some((gdi, dc)) = display {
                user.dispatch_sent_message_on_display(target, message, token, send_reply, gdi, dc)?;
                return Ok(true);
            }
        }
        let result = match message.id {
            USER_QUERY_CHILDREN => match local_child_ids(user, target) {
                Ok(ids) => {
                    write_words(token, &ids)?;
                    return Ok(true);
                }
                Err(error) => Err(error),
            },
            USER_GET_CLASS_NAME => (|| {
                let window = user.session_handle(target)?;
                let capacity = message.wparam as usize;
                let mut name = [0; USER_WINDOW_CLASS_BYTES + 1];
                let output = name.get_mut(..capacity).ok_or(Error::InvalidParameter)?;
                let copied = user.get_class_name_into(window, output)? as usize;
                Ok(write_text(token, capacity, &output[..copied])? as i32)
            })(),
            USER_GET_WINDOW_TEXT => (|| {
                let window = user.session_handle(target)?;
                let text = user.get_window_text(window)?;
                Ok(write_text(token, message.wparam as usize, text)? as i32)
            })(),
            USER_GET_EDIT_LINE => (|| {
                let window = user.session_handle(target)?;
                let capacity = message.wparam as usize;
                let mut line = [0; MAX_EDIT_BYTES];
                let count = capacity.checked_sub(1).ok_or(Error::InvalidParameter)?;
                let output = line.get_mut(..count).ok_or(Error::InvalidParameter)?;
                let copied = user.get_edit_line(window, message.lparam as u32, output)?;
                Ok(write_text(token, capacity, &output[..copied])? as i32)
            })(),
            USER_GET_LISTBOX_TEXT => (|| {
                let window = user.session_handle(target)?;
                let capacity = message.wparam as usize;
                let mut item = [0; dcpu32_win_user::MAX_TITLE_BYTES + 1];
                let output_len = capacity.min(item.len());
                let copied = user.get_listbox_text(window, message.lparam as u32, &mut item[..output_len])?;
                Ok(write_text(token, capacity, &item[..copied as usize])? as i32)
            })(),
            USER_SELECT_LISTBOX_STRING => user.session_handle(target)
                .and_then(|window| {
                    let start = (message.lparam != -1).then_some(message.lparam as u32);
                    let prefix = &payload[USER_MESSAGE_BYTES..];
                    if let Some((gdi, dc)) = display {
                        user.select_listbox_string_on_display(window, start, prefix, gdi, dc)
                    } else {
                        user.select_listbox_string(window, start, prefix)
                    }
                })
                .map(|index| index.map_or(-1, |index| index as i32)),
            USER_ADD_LISTBOX_STRING | USER_INSERT_LISTBOX_STRING => user.session_handle(target)
                .and_then(|window| {
                    let text = &payload[USER_MESSAGE_BYTES..];
                    let index = (message.lparam != -1).then_some(message.lparam as u32);
                    match (message.id == USER_ADD_LISTBOX_STRING, display) {
                        (true, Some((gdi, dc))) => user.add_listbox_string_on_display(window, text, gdi, dc),
                        (false, Some((gdi, dc))) => user.insert_listbox_string_on_display(window, index, text, gdi, dc),
                        (true, None) => user.add_listbox_string(window, text),
                        (false, None) => user.insert_listbox_string(window, index, text),
                    }
                })
                .map(|index| index as i32)
                .map_err(|error| match error {
                    Error::Capacity => Error::WindowSession(ENOSPC),
                    error => error,
                }),
            USER_SET_WINDOW_TEXT => user.session_handle(target)
                .and_then(|window| user.set_window_text(window, &payload[USER_MESSAGE_BYTES..]))
                .map(|()| 0),
            USER_REPLACE_EDIT_SELECTION => user.session_handle(target)
                .and_then(|window| {
                    let text = &payload[USER_MESSAGE_BYTES..];
                    if let Some((gdi, dc)) = display {
                        user.replace_edit_selection_on_display(window, text, gdi, dc)
                    } else {
                        user.replace_edit_selection(window, text)
                    }
                })
                .map(i32::from)
                .map_err(|error| match error {
                    Error::Capacity => Error::WindowSession(ENOSPC),
                    error => error,
                }),
            USER_GET_WINDOW_TEXT_LENGTH => user.session_handle(target)
                .and_then(|window| user.get_window_text_length(window))
                .map(|length| length as i32),
            USER_GET_EDIT_SELECTION => match user.session_handle(target).and_then(|window| user.get_edit_selection(window)) {
                Ok((start, end)) => {
                    write_words(token, &[start as i32, end as i32])?;
                    return Ok(true);
                }
                Err(error) => Err(error),
            },
            USER_SET_EDIT_SELECTION => user.session_handle(target)
                .and_then(|window| {
                    let cursor = message.lparam as u32;
                    if let Some((gdi, dc)) = display {
                        user.set_edit_selection_on_display(window, message.wparam, cursor, gdi, dc)
                    } else {
                        user.set_edit_selection(window, message.wparam, cursor)
                    }
                })
                .map(|()| 0),
            USER_SET_EDIT_RECT => {
                let bytes = &payload[USER_MESSAGE_BYTES..];
                let [left, top, right, bottom] = core::array::from_fn(|i| {
                    i32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap())
                });
                user.session_handle(target).and_then(|window| {
                    user.set_edit_rect(window, Rect::new(left, top, right, bottom), message.wparam != 0)
                }).map(|()| 0)
            }
            USER_UPDATE_WINDOW => {
                let rect = (length == USER_CALL_BYTES + USER_WINDOW_RECT_BYTES).then(|| {
                    let bytes = &bytes[USER_CALL_BYTES..length];
                    let [left, top, right, bottom] = core::array::from_fn(|i| {
                        i32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap())
                    });
                    Rect::new(left, top, right, bottom)
                });
                let options = UpdateOptions {
                    validate: message.wparam & USER_UPDATE_VALIDATE != 0,
                    non_client: message.wparam & USER_UPDATE_FRAME != 0,
                    erase: message.wparam & USER_UPDATE_ERASE != 0,
                    ..UpdateOptions::default()
                };
                user.session_handle(target).and_then(|window| user.apply_session_window_update(window, rect, options))
                    .map(i32::from)
            }
            USER_REFRESH_WINDOW_TREE => user.session_handle(target)
                .and_then(|window| user.refresh_window_tree_oem(window, display))
                .map(|()| 0),
            USER_QUERY_WINDOW_RECT | USER_QUERY_CLIENT_RECT | USER_QUERY_EDIT_RECT => {
                let rect = user.session_handle(target).and_then(|window| {
                    if message.id == USER_QUERY_WINDOW_RECT {
                        user.get_window_rect(window)
                    } else if message.id == USER_QUERY_EDIT_RECT {
                        user.get_edit_rect(window)
                    } else if message.wparam == USER_CLIENT_RECT_SCREEN {
                        user.track_session_client_bounds(window)
                    } else {
                        user.get_client_rect(window)
                    }
                });
                match rect {
                    Ok(rect) => {
                        write_words(token, &[rect.left, rect.top, rect.right, rect.bottom])?;
                        return Ok(true);
                    }
                    Err(error) => Err(error),
                }
            }
            USER_CLIENT_TO_SCREEN | USER_SCREEN_TO_CLIENT => {
                let point = Point::new(message.wparam as i32, message.lparam);
                let converted = user.session_handle(target).and_then(|window| {
                    if message.id == USER_CLIENT_TO_SCREEN {
                        user.client_to_screen(window, point)
                    } else {
                        user.screen_to_client(window, point)
                    }
                });
                match converted {
                    Ok(point) => {
                        write_words(token, &[point.x, point.y])?;
                        return Ok(true);
                    }
                    Err(error) => Err(error),
                }
            }
            USER_QUERY_WINDOW_CHILD => Ok(i32::from(local_session_child(
                user, SessionWindow { id: message.wparam, ..target }, target,
            ))),
            USER_QUERY_WINDOW_AT_POINT => local_session_window_at(user, target, Point::new(message.wparam as i32, message.lparam))
                .map(|window| window.map_or(0, |window| window.id) as i32),
            USER_QUERY_WINDOW_PARENT => match local_session_parent(user, target) {
                Ok(parent) if message.wparam == USER_PARENT_IDENTITY => {
                    let identity = parent.map_or([0, 0], |parent| [parent.process as i32, parent.id as i32]);
                    write_words(token, &identity)?;
                    return Ok(true);
                }
                Ok(parent) => Ok(parent.filter(|parent| parent.process == target.process)
                    .map_or(0, |parent| parent.id) as i32),
                Err(error) => Err(error),
            },
            USER_SUSPEND_DIALOG_OWNER => {
                let state = (|| {
                    let owner = user.session_handle(target)?;
                    let focus = super::window_session::get_session_focus()?;
                    let state = user.dialog_owner_input_state(owner, focus)?;
                    if state.enabled {
                        prepare_dialog_recovery(token, state)?;
                        if let Err(error) = user.enable_window(owner, false) {
                            let _ = user.enable_window(owner, true);
                            return Err(error);
                        }
                    }
                    Ok(state)
                })();
                match state {
                    Ok(state) => {
                        write_words(token, &[i32::from(state.enabled), i32::from(state.active),
                            state.focus.map_or(0, |focus| focus.id as i32)])?;
                        return Ok(true);
                    }
                    Err(error) => Err(error),
                }
            }
            USER_RESTORE_DIALOG_OWNER => restore_dialog_owner_input(
                user, target, message.wparam, message.lparam & 1 != 0,
            ).map(|()| 0),
            USER_ENABLE_WINDOW => user.session_handle(target)
                .and_then(|window| {
                    let enabled = message.wparam != 0;
                    let was_enabled = if let Some((gdi, dc)) = display
                        .filter(|_| user.get_class_name(window) == Ok(&b"LISTBOX"[..]))
                    {
                        user.enable_listbox_on_display(window, enabled, gdi, dc)?
                    } else {
                        user.enable_window(window, enabled)?
                    };
                    Ok(i32::from(!was_enabled))
                }),
            USER_QUERY_WINDOW_ENABLED => user.session_handle(target)
                .map(|window| i32::from(user.is_window_enabled(window))),
            USER_QUERY_WINDOW_VISIBILITY => user.session_handle(target)
                .map(|window| i32::from(user.is_window_visible(window))),
            _ => {
                if let Some((gdi, dc)) = display {
                    user.dispatch_sent_message_on_display(target, message, token, send_reply, gdi, dc)?;
                } else {
                    user.dispatch_sent_message(target, message, token, send_reply)?;
                }
                return Ok(true);
            }
        };
        send_reply(token, result)?;
        Ok(true)
    }
}

pub fn send_window_message(
    user: &mut User, target: SessionWindow, id: u32, wparam: u32, lparam: i32,
) -> Result<i32, Error> {
    send_window_message_impl(user, target, id, wparam, lparam, None)
}

/// Send synchronously and use the desktop surface for calls received while waiting.
pub fn send_window_message_on_display(
    user: &mut User, target: SessionWindow, id: u32, wparam: u32, lparam: i32,
    gdi: &mut Gdi<'_>, dc: DcHandle,
) -> Result<i32, Error> {
    send_window_message_impl(user, target, id, wparam, lparam, Some((gdi, dc)))
}

fn send_window_message_impl(
    user: &mut User, target: SessionWindow, id: u32, wparam: u32, lparam: i32,
    display: Option<(&mut Gdi<'_>, DcHandle)>,
) -> Result<i32, Error> {
    if target.process == getpid().map_err(Error::WindowSession)? {
        let window = user.session_handle(target)?;
        return match display {
            Some((gdi, dc)) => user.send_message_to_window_on_display(window, id, wparam, lparam, gdi, dc),
            None => user.send_message(window, id, wparam, lparam),
        };
    }
    let mut message = SessionMessage { process: target.process, window: target.id, id, wparam, lparam };
    if id >= WM_USER {
        let filtered = user.prepare_session_send(target, Message::application(id, wparam, lparam));
        if filtered.id < WM_USER {
            return Err(Error::InvalidParameter);
        }
        message.id = filtered.id;
        message.wparam = filtered.wparam;
        message.lparam = filtered.lparam;
    }
    call_session_with_display(user, &message.to_bytes(), display)
}

/// Request the frame/background update from the process that owns the window.
pub fn refresh_session_window_tree_oem(user: &mut User, target: SessionWindow) -> Result<(), Error> {
    if target.process == getpid().map_err(Error::WindowSession)? {
        let window = user.session_handle(target)?;
        return user.refresh_window_tree_oem(window, None);
    }
    send_window_message(user, target, USER_REFRESH_WINDOW_TREE, 0, 0).map(|_| ())
}

/// USER.125 on the graphical session.
pub fn invalidate_rect_session_oem(
    user: &mut User, window: Option<WindowHandle>, rect: Option<Rect>, erase: bool,
    gdi: &mut Gdi<'_>, dc: DcHandle,
) -> Result<(), Error> {
    let options = UpdateOptions { children: true, erase, ..UpdateOptions::default() };
    comp_update_rect_session_oem(user, window, rect, options, gdi, dc)
}

/// USER.127 on the graphical session.
pub fn validate_rect_session_oem(
    user: &mut User, window: Option<WindowHandle>, rect: Option<Rect>,
    gdi: &mut Gdi<'_>, dc: DcHandle,
) -> Result<(), Error> {
    let options = UpdateOptions { validate: true, children: true, ..UpdateOptions::default() };
    comp_update_rect_session_oem(user, window, rect, options, gdi, dc)
}

/// USER.316 on the 9P graphical session, including the null-HWND redraw.
pub fn comp_update_rect_session_oem(
    user: &mut User,
    window: Option<WindowHandle>,
    rect: Option<Rect>,
    options: UpdateOptions,
    gdi: &mut Gdi<'_>,
    display: DcHandle,
) -> Result<(), Error> {
    if let Some(window) = window.filter(|_| options.children) {
        match user.session_window(window) {
            Ok(root) => {
                let rect = rect.map(|rect| user.clip_oem_update_rect(window, rect)).transpose()?;
                if rect.is_some_and(Rect::is_empty) {
                    return Ok(());
                }
                return update_session_window_tree(user, root, rect, options, gdi, display);
            }
            Err(Error::Unsupported) => (),
            Err(error) => return Err(error),
        }
    }
    user.comp_update_rect_oem(window, rect, options, gdi, display)?;
    if window.is_none() {
        refresh_foreign_desktop_roots(user, gdi, display)?;
    }
    Ok(())
}

#[inline(never)]
fn update_session_window_tree(
    user: &mut User, root: SessionWindow, rect: Option<Rect>, options: UpdateOptions,
    gdi: &mut Gdi<'_>, dc: DcHandle,
) -> Result<(), Error> {
    let mut windows = [root; USER_SESSION_WINDOW_LIMIT];
    let (mut index, mut count) = (0, 1);
    while index < count {
        let target = windows[index];
        index += 1;
        let mut options = options;
        options.non_client |= target != root && !options.validate;
        let applied = if target.process == root.process {
            user.session_handle(target).and_then(|handle| user.apply_session_window_update(handle, rect, options))
        } else {
            apply_foreign_window_update(user, target, rect, options, gdi, dc)
        };
        match applied {
            Ok(false) => continue,
            Ok(true) => (),
            Err(Error::InvalidWindow | Error::WindowSession(ENOENT | ESRCH)) if target != root => continue,
            Err(error) => return Err(error),
        }
        let mut append = |child| -> Result<(), Error> {
            if windows[..count].contains(&child) {
                return Ok(());
            }
            *windows.get_mut(count).ok_or(Error::WindowSession(EIO))? = child;
            count += 1;
            Ok(())
        };
        match session_child_ids_with_display(user, target, Some((gdi, dc))) {
            Ok(ids) => {
                for id in ids.into_iter().take_while(|id| *id != 0) {
                    append(SessionWindow { id: id as u32, ..target })?;
                }
            }
            Err(Error::InvalidWindow) => continue,
            Err(error) => return Err(error),
        }
        let mut after = 0;
        loop {
            match next_foreign_child_with_display(user, target, after, Some((gdi, dc))) {
                Ok(Some(child)) => {
                    append(child)?;
                    after = child.id;
                }
                Ok(None) | Err(Error::InvalidWindow) => break,
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

fn apply_foreign_window_update(
    user: &mut User, target: SessionWindow, rect: Option<Rect>, options: UpdateOptions,
    gdi: &mut Gdi<'_>, dc: DcHandle,
) -> Result<bool, Error> {
    let wparam = u32::from(options.validate) * USER_UPDATE_VALIDATE
        | u32::from(options.non_client) * USER_UPDATE_FRAME
        | u32::from(options.erase) * USER_UPDATE_ERASE;
    let request = SessionMessage { process: target.process, window: target.id, id: USER_UPDATE_WINDOW, wparam, lparam: 0 };
    let mut bytes = [0; USER_MESSAGE_BYTES + USER_WINDOW_RECT_BYTES];
    bytes[..USER_MESSAGE_BYTES].copy_from_slice(&request.to_bytes());
    let length = if let Some(rect) = rect {
        for (field, edge) in bytes[USER_MESSAGE_BYTES..].chunks_exact_mut(4).zip([rect.left, rect.top, rect.right, rect.bottom]) {
            field.copy_from_slice(&edge.to_le_bytes());
        }
        bytes.len()
    } else {
        USER_MESSAGE_BYTES
    };
    match call_session_with_display(user, &bytes[..length], Some((gdi, dc)))? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(Error::WindowSession(EIO)),
    }
}

#[inline(never)]
fn refresh_foreign_desktop_roots(
    user: &mut User, gdi: &mut Gdi<'_>, dc: DcHandle,
) -> Result<(), Error> {
    let desktop = user.session_window(WindowHandle::DESKTOP)?;
    let mut roots = [None; USER_SESSION_WINDOW_LIMIT];
    let mut next = 0;
    for root in &mut roots {
        let query = SessionMessage {
            process: desktop.process, window: desktop.id,
            id: USER_QUERY_REFRESH_ROOT, wparam: next, lparam: 0,
        };
        match call_words_with_display(user, query, Some((gdi, dc)))?.map(|word| word as u32) {
            [0, 0] => break,
            [process, id] if process != 0 && process != desktop.process && id > next => {
                *root = Some(SessionWindow { process, id });
                next = id;
            }
            _ => return Err(Error::WindowSession(EIO)),
        }
    }
    let mut result = Ok(());
    for root in roots.into_iter().flatten() {
        match send_window_message_on_display(user, root, USER_REFRESH_WINDOW_TREE, 0, 0, gdi, dc) {
            Ok(_) | Err(Error::InvalidWindow | Error::WindowSession(ENOENT | ESRCH)) => (),
            Err(error) => result = result.and(Err(error)),
        }
    }
    result
}

/// Check the graphical session registry without waiting for the window's owner.
pub fn is_session_window(user: &mut User, target: SessionWindow) -> Result<bool, Error> {
    if target.id == 0 || target.process == 0 {
        return Ok(false);
    }
    user.session_window(WindowHandle::DESKTOP)?;
    let call = SendFile::open(O_RDWR)?;
    let request = SessionMessage {
        process: target.process, window: target.id, id: USER_QUERY_WINDOW_EXISTS, wparam: 0, lparam: 0,
    };
    match call.write(&request.to_bytes()) {
        Err(Error::WindowSession(ENOENT)) => return Ok(false),
        result => result?,
    }
    let mut reply = [0; USER_RESULT_BYTES];
    if super::read_reply(call.0, &mut reply).map_err(Error::WindowSession)? != reply.len() {
        return Err(Error::WindowSession(EIO));
    }
    if read_result(&reply)? != 1 {
        return Err(Error::WindowSession(EIO));
    }
    Ok(true)
}

/// Read the live visibility of a registered window in the graphical session.
pub fn is_session_window_visible(user: &mut User, target: SessionWindow) -> Result<bool, Error> {
    query_window_flag(user, target, USER_QUERY_WINDOW_VISIBILITY, User::is_window_visible)
}

/// Read the live enabled flag of a registered window in the graphical session.
pub fn is_session_window_enabled(user: &mut User, target: SessionWindow) -> Result<bool, Error> {
    query_window_flag(user, target, USER_QUERY_WINDOW_ENABLED, User::is_window_enabled)
}

/// Change a registered window's enabled state and return whether it was disabled.
pub fn enable_session_window(user: &mut User, target: SessionWindow, enable: bool) -> Result<bool, Error> {
    if target.id == 0 || target.process == 0 {
        return Err(Error::InvalidWindow);
    }
    if target.process == getpid().map_err(Error::WindowSession)? {
        return user.enable_window(user.session_handle(target)?, enable).map(|was_enabled| !was_enabled);
    }
    call_window_operation(user, target, USER_ENABLE_WINDOW, u32::from(enable)).and_then(window_result_bool)
}

/// Run a modal dialog using a window registered in the graphical session as its owner.
pub fn session_dialog_box<E>(
    user: &mut User,
    resources: &dcpu32_win_user::resources::Resources<'_>,
    resource: dcpu32_win_user::resources::ResourceId<'_>,
    mut spec: dcpu32_win_user::DialogSpec,
    owner: SessionWindow,
    wait: impl FnMut(&mut User) -> Result<bool, E>,
    dispatch: impl FnMut(&mut User, Message) -> Result<(), E>,
) -> Result<Option<i32>, dcpu32_win_user::DialogBoxError<E>> {
    if spec.owner.is_some() {
        return Err(Error::InvalidParameter.into());
    }
    if owner.process == getpid().map_err(Error::WindowSession)? {
        spec.owner = Some(user.session_handle(owner)?);
        return user.dialog_box(resources, resource, spec, wait, dispatch);
    }
    let client_origin = session_client_to_screen(user, owner, Point::default())?;
    user.dialog_box_with_session_owner(
        resources, resource, spec, session_dialog_owner(owner, client_origin),
        wait, dispatch,
    )
}

fn session_dialog_owner(window: SessionWindow, client_origin: Point) -> dcpu32_win_user::SessionDialogOwner {
    dcpu32_win_user::SessionDialogOwner {
        window,
        client_origin,
        client_bounds: session_dialog_parent_bounds,
        suspend: suspend_session_dialog_owner,
        restore_input: restore_session_dialog_owner,
        enable: |user, window, enabled| enable_session_window(user, window, enabled).map(|disabled| !disabled),
    }
}

pub(super) fn session_dialog_parent_bounds(user: &mut User, owner: SessionWindow) -> Result<Rect, Error> {
    let request = SessionMessage {
        process: owner.process, window: owner.id, id: USER_QUERY_CLIENT_RECT,
        wparam: USER_CLIENT_RECT_SCREEN, lparam: 0,
    };
    let [left, top, right, bottom] = call_words(user, request)?;
    Ok(Rect::new(left, top, right, bottom))
}

fn prepare_dialog_recovery(token: u32, state: dcpu32_win_user::SessionDialogOwnerState) -> Result<(), Error> {
    let mut packet = [0; USER_REPLY_BYTES + 8];
    packet[..4].copy_from_slice(&token.to_le_bytes());
    packet[4..8].copy_from_slice(&USER_PREPARE_DIALOG_OWNER.to_le_bytes());
    packet[USER_REPLY_BYTES..USER_REPLY_BYTES + 4].copy_from_slice(&u32::from(state.active).to_le_bytes());
    packet[USER_REPLY_BYTES + 4..].copy_from_slice(&state.focus.map_or(0, |focus| focus.id).to_le_bytes());
    SendFile::open(O_WRONLY)?.write(&packet)
}

fn restore_dialog_owner_input(
    user: &mut User, target: SessionWindow, focus: u32, activate: bool,
) -> Result<(), Error> {
    let owner = user.session_handle(target)?;
    let modal = super::window_session::get_session_system_modal()?;
    user.receive_session_system_modal(modal);
    if modal.is_some_and(|window| window.process != target.process) {
        return Ok(());
    }
    let focus = (focus != 0).then_some(SessionWindow { id: focus, ..target });
    user.restore_dialog_owner_input(owner, activate, focus)
}

fn suspend_session_dialog_owner(user: &mut User, owner: SessionWindow) -> Result<dcpu32_win_user::SessionDialogOwnerState, Error> {
    let request = SessionMessage {
        process: owner.process, window: owner.id, id: USER_SUSPEND_DIALOG_OWNER, wparam: 0, lparam: 0,
    };
    let [enabled, active, focus] = call_words(user, request)?;
    Ok(dcpu32_win_user::SessionDialogOwnerState {
        enabled: window_result_bool(enabled)?,
        active: window_result_bool(active)?,
        focus: (focus != 0).then_some(SessionWindow { id: focus as u32, ..owner }),
    })
}

fn restore_session_dialog_owner(
    user: &mut User, owner: SessionWindow, state: dcpu32_win_user::SessionDialogOwnerState,
) -> Result<(), Error> {
    let request = SessionMessage {
        process: owner.process, window: owner.id, id: USER_RESTORE_DIALOG_OWNER,
        wparam: state.focus.map_or(0, |focus| focus.id), lparam: i32::from(state.active) | (i32::from(state.enabled) << 1),
    };
    call_session(user, &request.to_bytes()).map(|_| ()).map_err(window_query_error)
}

/// Copy the class name of a registered window into a bounded C string.
pub fn get_session_class_name(
    user: &mut User, target: SessionWindow, output: &mut [u8],
) -> Result<u32, Error> {
    if target.id == 0 || target.process == 0 {
        return Err(Error::InvalidWindow);
    }
    if target.process == getpid().map_err(Error::WindowSession)? {
        return user.get_class_name_into(user.session_handle(target)?, output);
    }
    let capacity = output.len().min(USER_WINDOW_CLASS_BYTES + 1);
    let request = SessionMessage {
        process: target.process, window: target.id, id: USER_GET_CLASS_NAME,
        wparam: capacity as u32, lparam: 0,
    };
    call_text(user, &request.to_bytes(), &mut output[..capacity])
        .map(|copied| copied as u32).map_err(window_query_error)
}

/// Copy a registered window's text and terminate it with NUL if the buffer fits one.
pub fn get_session_window_text(
    user: &mut User, target: SessionWindow, output: &mut [u8],
) -> Result<u32, Error> {
    if target.id == 0 || target.process == 0 {
        return Err(Error::InvalidWindow);
    }
    if target.process == getpid().map_err(Error::WindowSession)? {
        return user.get_window_text_into(user.session_handle(target)?, output);
    }
    let capacity = output.len().min(USER_WINDOW_TEXT_BYTES);
    let request = SessionMessage {
        process: target.process, window: target.id, id: USER_GET_WINDOW_TEXT,
        wparam: capacity as u32, lparam: 0,
    };
    call_text(user, &request.to_bytes(), &mut output[..capacity])
        .map(|copied| copied as u32).map_err(window_text_error)
}

/// Read a registered window's text length through its length-message handler.
pub fn get_session_window_text_length(user: &mut User, target: SessionWindow) -> Result<u32, Error> {
    if target.id == 0 || target.process == 0 {
        return Err(Error::InvalidWindow);
    }
    if target.process == getpid().map_err(Error::WindowSession)? {
        return user.get_window_text_length(user.session_handle(target)?);
    }
    let length = call_window_operation(user, target, USER_GET_WINDOW_TEXT_LENGTH, 0)
        .map_err(window_text_error)?;
    u32::try_from(length).map_err(|_| Error::WindowSession(EIO))
}

/// Set a registered window's text through the owner's USER text handler.
pub fn set_session_window_text(
    user: &mut User, target: SessionWindow, text: &[u8],
) -> Result<(), Error> {
    if target.id == 0 || target.process == 0 {
        return Err(Error::InvalidWindow);
    }
    if target.process == getpid().map_err(Error::WindowSession)? {
        return user.set_window_text(user.session_handle(target)?, text);
    }
    send_window_text(user, target, USER_SET_WINDOW_TEXT, 0, text).map(|_| ())
}

/// Replace the selection of a registered EDIT through its owning USER process.
pub fn replace_session_edit_selection(
    user: &mut User, target: SessionWindow, text: &[u8],
) -> Result<bool, Error> {
    if target.id == 0 || target.process == 0 {
        return Err(Error::InvalidWindow);
    }
    if text.len() > MAX_EDIT_BYTES || text.contains(&0) {
        return Err(Error::InvalidParameter);
    }
    if target.process == getpid().map_err(Error::WindowSession)? {
        return user.replace_edit_selection(user.session_handle(target)?, text);
    }
    let result = send_window_text(user, target, USER_REPLACE_EDIT_SELECTION, 0, text).map_err(|error| match error {
        Error::WindowSession(ENOSPC) => Error::Capacity,
        error => error,
    })?;
    window_result_bool(result)
}

fn send_window_text(user: &mut User, target: SessionWindow, id: u32, lparam: i32, text: &[u8]) -> Result<i32, Error> {
    if text.len() > MAX_EDIT_BYTES || text.contains(&0) {
        return Err(Error::InvalidParameter);
    }
    let message = SessionMessage {
        process: target.process, window: target.id, id,
        wparam: text.len() as u32, lparam,
    };
    let mut request = [0; USER_SET_WINDOW_TEXT_PREFIX.len() + USER_MESSAGE_BYTES + MAX_EDIT_BYTES];
    let request = &mut request[..USER_SET_WINDOW_TEXT_PREFIX.len() + USER_MESSAGE_BYTES + text.len()];
    let (prefix, body) = request.split_at_mut(USER_SET_WINDOW_TEXT_PREFIX.len());
    prefix.copy_from_slice(&USER_SET_WINDOW_TEXT_PREFIX);
    body[..USER_MESSAGE_BYTES].copy_from_slice(&message.to_bytes());
    body[USER_MESSAGE_BYTES..].copy_from_slice(text);
    call_session(user, request).map_err(window_text_error)
}

/// Get a window's outer bounds in screen coordinates.
pub fn get_session_window_rect(user: &mut User, target: SessionWindow) -> Result<Rect, Error> {
    get_session_rect(user, target, USER_QUERY_WINDOW_RECT, User::get_window_rect)
}

/// Get a window's client bounds relative to its client origin.
pub fn get_session_client_rect(user: &mut User, target: SessionWindow) -> Result<Rect, Error> {
    get_session_rect(user, target, USER_QUERY_CLIENT_RECT, User::get_client_rect)
}

pub fn get_session_edit_rect(user: &mut User, target: SessionWindow) -> Result<Rect, Error> {
    get_session_rect(user, target, USER_QUERY_EDIT_RECT, User::get_edit_rect)
}

/// Return the ordered byte endpoints of a registered EDIT selection.
pub fn get_session_edit_selection(user: &mut User, target: SessionWindow) -> Result<(u32, u32), Error> {
    if target.id == 0 || target.process == 0 {
        return Err(Error::InvalidWindow);
    }
    if target.process == getpid().map_err(Error::WindowSession)? {
        return user.get_edit_selection(user.session_handle(target)?);
    }
    let request = SessionMessage {
        process: target.process, window: target.id, id: USER_GET_EDIT_SELECTION, wparam: 0, lparam: 0,
    };
    let [start, end] = call_words(user, request)?;
    Ok((start as u32, end as u32))
}

/// Set the selection anchor and cursor by byte offset in the owning USER process.
pub fn set_session_edit_selection(
    user: &mut User, target: SessionWindow, anchor: u32, cursor: u32,
) -> Result<(), Error> {
    if target.id == 0 || target.process == 0 {
        return Err(Error::InvalidWindow);
    }
    if target.process == getpid().map_err(Error::WindowSession)? {
        return user.set_edit_selection(user.session_handle(target)?, anchor, cursor);
    }
    let request = SessionMessage {
        process: target.process, window: target.id, id: USER_SET_EDIT_SELECTION,
        wparam: anchor, lparam: cursor as i32,
    };
    call_session(user, &request.to_bytes()).map(|_| ()).map_err(window_query_error)
}

/// Copy a display row from a registered EDIT and return the bytes copied.
pub fn get_session_edit_line(
    user: &mut User, target: SessionWindow, row: u32, output: &mut [u8],
) -> Result<usize, Error> {
    if target.id == 0 || target.process == 0 {
        return Err(Error::InvalidWindow);
    }
    if target.process == getpid().map_err(Error::WindowSession)? {
        return user.get_edit_line(user.session_handle(target)?, row, output);
    }
    let capacity = output.len().min(MAX_EDIT_BYTES) + 1;
    let request = SessionMessage {
        process: target.process, window: target.id, id: USER_GET_EDIT_LINE,
        wparam: capacity as u32, lparam: row as i32,
    };
    let mut line = [0; USER_WINDOW_TEXT_BYTES];
    let count = call_text(user, &request.to_bytes(), &mut line[..capacity]).map_err(window_text_error)?;
    output[..count].copy_from_slice(&line[..count]);
    Ok(count)
}

/// Copy a LISTBOX item's bytes through its owner, with room for a trailing NUL.
pub fn get_session_listbox_text(
    user: &mut User, target: SessionWindow, index: u32, output: &mut [u8],
) -> Result<u32, Error> {
    if target.id == 0 || target.process == 0 {
        return Err(Error::InvalidWindow);
    }
    if target.process == getpid().map_err(Error::WindowSession)? {
        return user.get_listbox_text(user.session_handle(target)?, index, output);
    }
    let capacity = output.len().min(dcpu32_win_user::MAX_TITLE_BYTES + 1);
    let request = SessionMessage {
        process: target.process, window: target.id, id: USER_GET_LISTBOX_TEXT,
        wparam: capacity as u32, lparam: index as i32,
    };
    call_text(user, &request.to_bytes(), &mut output[..capacity])
        .map(|copied| copied as u32)
        .map_err(window_text_error)
}

/// Search after the starting item and select the match in the owning USER process.
pub fn select_session_listbox_string(
    user: &mut User, target: SessionWindow, start: Option<u32>, prefix: &[u8],
) -> Result<Option<u32>, Error> {
    if target.id == 0 || target.process == 0 {
        return Err(Error::InvalidWindow);
    }
    if target.process == getpid().map_err(Error::WindowSession)? {
        return user.select_listbox_string(user.session_handle(target)?, start, prefix);
    }
    if prefix.contains(&0) {
        return Err(Error::InvalidParameter);
    }
    // A longer prefix cannot match even the longest native item.
    let prefix = &prefix[..prefix.len().min(dcpu32_win_user::MAX_TITLE_BYTES + 1)];
    match send_window_text(user, target, USER_SELECT_LISTBOX_STRING, start.map_or(-1, |index| index as i32), prefix)? {
        -1 => Ok(None),
        index if (0..dcpu32_win_user::MAX_LIST_ITEMS as i32).contains(&index) => Ok(Some(index as u32)),
        _ => Err(Error::WindowSession(EIO)),
    }
}

/// Add a string using the LISTBOX owner's sorting style.
pub fn add_session_listbox_string(
    user: &mut User, target: SessionWindow, text: &[u8],
) -> Result<u32, Error> {
    store_session_listbox_string(user, target, true, None, text)
}

/// Insert at a given item index, or append when no index is supplied.
pub fn insert_session_listbox_string(
    user: &mut User, target: SessionWindow, index: Option<u32>, text: &[u8],
) -> Result<u32, Error> {
    store_session_listbox_string(user, target, false, index, text)
}

fn store_session_listbox_string(
    user: &mut User, target: SessionWindow, add: bool, index: Option<u32>, text: &[u8],
) -> Result<u32, Error> {
    if target.id == 0 || target.process == 0 {
        return Err(Error::InvalidWindow);
    }
    if index == Some(u32::MAX) {
        return Err(Error::InvalidParameter);
    }
    if target.process == getpid().map_err(Error::WindowSession)? {
        let window = user.session_handle(target)?;
        return if add {
            user.add_listbox_string(window, text)
        } else {
            user.insert_listbox_string(window, index, text)
        };
    }
    if text.len() > dcpu32_win_user::MAX_TITLE_BYTES {
        return Err(Error::InvalidParameter);
    }
    let (id, lparam) = if add {
        (USER_ADD_LISTBOX_STRING, 0)
    } else {
        (USER_INSERT_LISTBOX_STRING, index.map_or(-1, |index| index as i32))
    };
    let result = send_window_text(user, target, id, lparam, text).map_err(|error| match error {
        Error::WindowSession(ENOSPC) => Error::Capacity,
        error => error,
    })?;
    if (0..dcpu32_win_user::MAX_LIST_ITEMS as i32).contains(&result) {
        Ok(result as u32)
    } else {
        Err(Error::WindowSession(EIO))
    }
}

pub fn set_session_edit_rect(user: &mut User, target: SessionWindow, rect: Rect, show: bool) -> Result<(), Error> {
    if target.id == 0 || target.process == 0 {
        return Err(Error::InvalidWindow);
    }
    if target.process == getpid().map_err(Error::WindowSession)? {
        return user.set_edit_rect(user.session_handle(target)?, rect, show);
    }
    let message = SessionMessage {
        process: target.process, window: target.id, id: USER_SET_EDIT_RECT,
        wparam: u32::from(show), lparam: 0,
    };
    let mut request = [0; USER_MESSAGE_BYTES + USER_WINDOW_RECT_BYTES];
    let (header, rectangle) = request.split_at_mut(USER_MESSAGE_BYTES);
    header.copy_from_slice(&message.to_bytes());
    for (field, coordinate) in rectangle.chunks_exact_mut(4).zip([rect.left, rect.top, rect.right, rect.bottom]) {
        field.copy_from_slice(&coordinate.to_le_bytes());
    }
    call_session(user, &request).map(|_| ()).map_err(|error| match error {
        Error::WindowSession(EINVAL) => Error::InvalidParameter,
        error => window_query_error(error),
    })
}

/// Return the session identity of the window or descendant at a screen point.
pub fn session_window_from_point(user: &mut User, point: Point) -> Result<Option<SessionWindow>, Error> {
    if !user.get_window_rect(WindowHandle::DESKTOP)?.contains(point) {
        return Ok(None);
    }
    let process = getpid().map_err(Error::WindowSession)?;
    let matched = super::window_session::find_session_window_at(user, point, |user, target| {
        let result = if target.process == process {
            local_session_window_at(user, target, point)
        } else {
            let request = SessionMessage {
                process: target.process, window: target.id, id: USER_QUERY_WINDOW_AT_POINT,
                wparam: point.x as u32, lparam: point.y,
            };
            call_session(user, &request.to_bytes()).map(|id| {
                (id != 0).then_some(SessionWindow { id: id as u32, ..target })
            })
        };
        match result {
            Err(Error::InvalidWindow | Error::WindowSession(ENOENT | ESRCH)) => Ok(None),
            result => result,
        }
    })?;
    if let Some(window) = matched {
        Ok(Some(window))
    } else {
        user.session_window(WindowHandle::DESKTOP).map(Some)
    }
}

fn local_session_window_at(user: &mut User, target: SessionWindow, point: Point) -> Result<Option<SessionWindow>, Error> {
    let root = user.session_handle(target)?;
    let modal = super::window_session::get_session_system_modal()?;
    user.receive_session_system_modal(modal);
    let process_accepts_input = modal.is_none_or(|modal| modal.process == target.process);
    user.query_session_window_from_point_in(root, point, process_accepts_input)
        .map(|window| user.session_window(window)).transpose()
}

/// Convert a client coordinate to the screen coordinate of a session window.
pub fn session_client_to_screen(user: &mut User, target: SessionWindow, point: Point) -> Result<Point, Error> {
    map_session_point(user, target, point, USER_CLIENT_TO_SCREEN, User::client_to_screen)
}

/// Convert a screen coordinate to the client coordinate of a session window.
pub fn session_screen_to_client(user: &mut User, target: SessionWindow, point: Point) -> Result<Point, Error> {
    map_session_point(user, target, point, USER_SCREEN_TO_CLIENT, User::screen_to_client)
}

fn map_session_point(
    user: &mut User, target: SessionWindow, point: Point, id: u32,
    map_local: fn(&User, WindowHandle, Point) -> Result<Point, Error>,
) -> Result<Point, Error> {
    if target.id == 0 || target.process == 0 {
        return Err(Error::InvalidWindow);
    }
    if target.process == getpid().map_err(Error::WindowSession)? {
        return map_local(user, user.session_handle(target)?, point);
    }
    let request = SessionMessage {
        process: target.process, window: target.id, id, wparam: point.x as u32, lparam: point.y,
    };
    match call_words(user, request) {
        Ok([x, y]) => Ok(Point::new(x, y)),
        Err(Error::WindowSession(EINVAL)) => Err(Error::InvalidParameter),
        Err(error) => Err(error),
    }
}

fn get_session_rect(
    user: &mut User, target: SessionWindow, id: u32,
    read_local: fn(&User, WindowHandle) -> Result<Rect, Error>,
) -> Result<Rect, Error> {
    if target.id == 0 || target.process == 0 {
        return Err(Error::InvalidWindow);
    }
    if target.process == getpid().map_err(Error::WindowSession)? {
        return read_local(user, user.session_handle(target)?);
    }
    let request = SessionMessage {
        process: target.process, window: target.id, id, wparam: 0, lparam: 0,
    };
    let [left, top, right, bottom] = call_words(user, request)?;
    Ok(Rect::new(left, top, right, bottom))
}

fn call_words<const N: usize>(user: &mut User, request: SessionMessage) -> Result<[i32; N], Error> {
    call_words_with_display(user, request, None)
}

fn call_words_with_display<const N: usize>(
    user: &mut User, request: SessionMessage, display: Option<(&mut Gdi<'_>, DcHandle)>,
) -> Result<[i32; N], Error> {
    let mut reply = [0; USER_RESULT_BYTES + USER_CHILD_SLOTS * 4];
    let payload = call_payload(user, &request.to_bytes(), &mut reply, display).map_err(window_query_error)?;
    let (words, tail) = payload.as_chunks::<4>();
    let words: &[[u8; 4]; N] = words.try_into().map_err(|_| Error::WindowSession(EIO))?;
    if !tail.is_empty() {
        return Err(Error::WindowSession(EIO));
    }
    Ok(words.map(i32::from_le_bytes))
}

const _: () = assert!(USER_CHILD_SLOTS == dcpu32_win_user::MAX_WINDOWS);

fn local_child_ids(user: &mut User, parent: SessionWindow) -> Result<[i32; USER_CHILD_SLOTS], Error> {
    let children = user.direct_child_windows(user.session_handle(parent)?)?;
    let mut ids = [0; USER_CHILD_SLOTS];
    for (id, child) in ids.iter_mut().zip(children.into_iter().flatten()) {
        *id = user.session_window(child)?.id as i32;
    }
    Ok(ids)
}

fn session_child_ids(user: &mut User, parent: SessionWindow) -> Result<[i32; USER_CHILD_SLOTS], Error> {
    session_child_ids_with_display(user, parent, None)
}

fn session_child_ids_with_display(
    user: &mut User, parent: SessionWindow, display: Option<(&mut Gdi<'_>, DcHandle)>,
) -> Result<[i32; USER_CHILD_SLOTS], Error> {
    if parent.process == getpid().map_err(Error::WindowSession)? {
        return local_child_ids(user, parent);
    }
    let request = SessionMessage { process: parent.process, window: parent.id, id: USER_QUERY_CHILDREN, wparam: 0, lparam: 0 };
    let ids: [i32; USER_CHILD_SLOTS] = call_words_with_display(user, request, display)?;
    for (index, &id) in ids.iter().enumerate() {
        if id != 0 && (ids[..index].contains(&0) || ids[..index].contains(&id) || id as u32 == parent.id) {
            return Err(Error::WindowSession(EIO));
        }
    }
    Ok(ids)
}

fn next_foreign_child(
    user: &mut User, parent: SessionWindow, after: u32,
) -> Result<Option<SessionWindow>, Error> {
    next_foreign_child_with_display(user, parent, after, None)
}

fn next_foreign_child_with_display(
    user: &mut User, parent: SessionWindow, after: u32, display: Option<(&mut Gdi<'_>, DcHandle)>,
) -> Result<Option<SessionWindow>, Error> {
    let request = SessionMessage {
        process: parent.process, window: parent.id, id: USER_QUERY_FOREIGN_CHILD, wparam: after, lparam: 0,
    };
    match call_words_with_display(user, request, display)?.map(|word| word as u32) {
        [0, 0] => Ok(None),
        [process, id] if process != 0 && process != parent.process && id > after => {
            Ok(Some(SessionWindow { process, id }))
        }
        _ => Err(Error::WindowSession(EIO)),
    }
}

/// Visit structural descendants in the caller, with local siblings in USER order
/// followed by other processes' children in session ID order.
pub fn enum_session_child_windows(
    user: &mut User, parent: SessionWindow, parameter: i32,
    mut visit: impl FnMut(&mut User, SessionWindow, i32) -> bool,
) -> Result<bool, Error> {
    fn visit_child(
        user: &mut User, child: SessionWindow, parameter: i32, depth: usize,
        visit: &mut impl FnMut(&mut User, SessionWindow, i32) -> bool,
    ) -> Result<bool, Error> {
        if depth >= USER_SESSION_WINDOW_LIMIT {
            return Err(Error::WindowSession(EIO));
        }
        if !visit(user, child, parameter) {
            return Ok(false);
        }
        match walk(user, child, parameter, depth + 1, visit) {
            Err(Error::InvalidWindow) => Ok(true),
            result => result,
        }
    }

    fn walk(
        user: &mut User, parent: SessionWindow, parameter: i32, depth: usize,
        visit: &mut impl FnMut(&mut User, SessionWindow, i32) -> bool,
    ) -> Result<bool, Error> {
        // A registered session node may have no local USER handle.
        let mut ids = match session_child_ids(user, parent) {
            Err(Error::InvalidWindow) if is_session_window(user, parent)? => [0; USER_CHILD_SLOTS],
            result => result?,
        };
        let mut index = 0;
        while index < ids.len() && ids[index] != 0 {
            let id = ids[index];
            index += 1;
            let order = match session_child_ids(user, parent) {
                Err(Error::InvalidWindow) => break,
                result => result?,
            };
            let Some(position) = order.iter().position(|&candidate| candidate == id) else { continue };
            ids = order;
            index = position + 1;
            let child = SessionWindow { id: id as u32, ..parent };
            if !visit_child(user, child, parameter, depth, visit)? {
                return Ok(false);
            }
        }
        let mut after = 0;
        loop {
            let child = match next_foreign_child(user, parent, after) {
                Ok(Some(child)) => child,
                Ok(None) | Err(Error::InvalidWindow) => break,
                Err(error) => return Err(error),
            };
            after = child.id;
            if !visit_child(user, child, parameter, depth, visit)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
    if parent.process == 0 || parent.id == 0 {
        return Err(Error::InvalidWindow);
    }
    walk(user, parent, parameter, 0, &mut visit)
}

/// Get a registered window's structural parent or popup owner.
pub fn get_session_parent(user: &mut User, target: SessionWindow) -> Result<Option<SessionWindow>, Error> {
    if target.id == 0 || target.process == 0 {
        return Err(Error::InvalidWindow);
    }
    let request = SessionMessage {
        process: target.process, window: target.id, id: USER_QUERY_WINDOW_PARENT,
        wparam: USER_PARENT_IDENTITY, lparam: 0,
    };
    match call_words(user, request)? {
        [0, 0] => Ok(None),
        [0, _] | [_, 0] => Err(Error::WindowSession(EIO)),
        [process, id] => Ok(Some(SessionWindow { process: process as u32, id: id as u32 })),
    }
}

/// Exchange the parent of a window owned by this process using session identities.
pub fn set_session_window_parent(
    user: &mut User, window: WindowHandle, parent: Option<SessionWindow>,
) -> Result<Option<SessionWindow>, Error> {
    let child = user.session_window(window)?;
    let previous = get_session_parent(user, child)?;
    if let Some(parent) = parent.filter(|parent| parent.process != child.process) {
        let client = session_dialog_parent_bounds(user, parent)?;
        user.set_foreign_window_parent(window, session_dialog_owner(parent, Point::new(client.left, client.top)), client)?;
        // A move before the link was registered could not notify this child.
        if let Ok(current) = session_dialog_parent_bounds(user, parent) {
            let _ = user.update_session_parent_client(window, parent, current);
        }
    } else {
        let local = parent.map(|parent| user.session_handle(parent)).transpose()?;
        user.set_window_parent(window, local)?;
    }
    Ok(previous)
}

fn local_session_parent(user: &mut User, target: SessionWindow) -> Result<Option<SessionWindow>, Error> {
    let window = user.session_handle(target)?;
    if let Some(owner) = user.foreign_popup_owner(window)? {
        return is_session_window(user, owner).map(|exists| exists.then_some(owner));
    }
    user.get_parent(window)?.map(|parent| user.session_window(parent)).transpose()
}

/// Check the structural child chain of two registered windows.
pub fn is_session_child(user: &mut User, parent: SessionWindow, child: SessionWindow) -> Result<bool, Error> {
    if parent.process == 0 || child.process == 0 || parent.id == 0 || child.id == 0 {
        return Ok(false);
    }
    if parent.process == child.process && child.process == getpid().map_err(Error::WindowSession)?
        && local_session_child(user, parent, child)
    {
        return Ok(true);
    }
    let request = SessionMessage {
        process: child.process, window: child.id, id: USER_QUERY_SESSION_ANCESTOR,
        wparam: parent.id, lparam: parent.process as i32,
    };
    match call_session(user, &request.to_bytes()).map_err(window_query_error) {
        Err(Error::InvalidWindow) => Ok(false),
        result => result.and_then(window_result_bool),
    }
}

fn local_session_child(user: &User, parent: SessionWindow, child: SessionWindow) -> bool {
    matches!((user.session_handle(parent), user.session_handle(child)),
        (Ok(parent), Ok(child)) if user.is_child(parent, child))
}

fn query_window_flag(
    user: &mut User, target: SessionWindow, id: u32, read_local: fn(&User, WindowHandle) -> bool,
) -> Result<bool, Error> {
    if target.id == 0 || target.process == 0 {
        return Err(Error::InvalidWindow);
    }
    if target.process == getpid().map_err(Error::WindowSession)? {
        return Ok(read_local(user, user.session_handle(target)?));
    }
    call_window_operation(user, target, id, 0).and_then(window_result_bool)
}

fn call_window_operation(user: &mut User, target: SessionWindow, id: u32, wparam: u32) -> Result<i32, Error> {
    let request = SessionMessage {
        process: target.process, window: target.id, id, wparam, lparam: 0,
    };
    call_session(user, &request.to_bytes()).map_err(window_query_error)
}

fn window_query_error(error: Error) -> Error {
    match error {
        Error::WindowSession(ENOENT | ESRCH) => Error::InvalidWindow,
        error => error,
    }
}

fn window_text_error(error: Error) -> Error {
    match error {
        Error::WindowSession(EINVAL) => Error::InvalidParameter,
        error => window_query_error(error),
    }
}

fn window_result_bool(value: i32) -> Result<bool, Error> {
    match value {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(Error::WindowSession(EIO)),
    }
}

/// Ask the session's other applications to end, then notify them of the result.
pub fn negotiate_session_end(user: &mut User) -> Result<bool, Error> {
    let process = user.session_window(WindowHandle::DESKTOP)?.process;
    let mut buffer = [0; USER_TOP_LEVEL_SNAPSHOT_BYTES];
    let windows = super::window_session::ordered_session_windows(user, &mut buffer)?;
    let query = (|| {
        for window in windows.filter(|window| window.process != process) {
            match send_window_message(user, window, WM_QUERYENDSESSION, 2, 0) {
                Ok(0) => return Ok(false),
                Ok(_) | Err(Error::InvalidWindow | Error::WindowSession(ENOENT | ESRCH)) => (),
                Err(error) => return Err(error),
            }
        }
        Ok(true)
    })();

    let accepted = query == Ok(true);
    let notify = (|| {
        let windows = super::window_session::ordered_session_windows(user, &mut buffer)?;
        let mut result = Ok(());
        for window in windows.filter(|window| window.process != process) {
            match send_window_message(user, window, WM_ENDSESSION, u32::from(accepted), 0) {
                Ok(_) | Err(Error::InvalidWindow | Error::WindowSession(ENOENT | ESRCH)) => (),
                Err(error) => result = result.and(Err(error)),
            }
        }
        result
    })();
    query.and_then(|accepted| notify.map(|()| accepted))
}

pub(super) fn send_broadcast(user: &mut User, id: u32, wparam: u32, lparam: i32) -> Result<i32, Error> {
    let mut buffer = [0; USER_TOP_LEVEL_SNAPSHOT_BYTES];
    let windows = super::window_session::ordered_session_windows(user, &mut buffer)?;
    let mut result = Ok(1);
    for window in windows {
        match send_window_message(user, window, id, wparam, lparam) {
            Ok(_) | Err(Error::InvalidWindow | Error::WindowSession(ENOENT | ESRCH)) => (),
            Err(error) => result = result.and(Err(error)),
        }
    }
    result
}

/// Send a clipboard notification from its receiving window to its next viewer.
pub fn forward_clipboard_message(user: &mut User, message: Message, next: SessionWindow) -> Result<i32, Error> {
    if !matches!(message.id, WM_DRAWCLIPBOARD | WM_CHANGECBCHAIN) {
        return Err(Error::InvalidParameter);
    }
    let viewer = user.session_window(message.window.ok_or(Error::InvalidWindow)?)?;
    let forward = SessionMessage {
        process: next.process, window: next.id, id: message.id, wparam: message.wparam, lparam: message.lparam,
    };
    let mut bytes = [0; USER_VIEWER_SEND_BYTES];
    bytes[..USER_MESSAGE_BYTES].copy_from_slice(&forward.to_bytes());
    bytes[USER_MESSAGE_BYTES..].copy_from_slice(&viewer.id.to_le_bytes());
    call_session(user, &bytes)
}

pub(super) fn call_session(user: &mut User, request: &[u8]) -> Result<i32, Error> {
    call_session_with_display(user, request, None)
}

pub(super) fn send_size_box_command(
    user: &mut User, source: SessionWindow, target: SessionWindow, command: u32, point: Point,
) -> Result<(), Error> {
    let message = SessionMessage {
        process: target.process, window: target.id,
        id: dcpu32_user::ninep::USER_SIZE_BOX_COMMAND, wparam: command, lparam: 0,
    };
    let mut request = [0; USER_MESSAGE_BYTES + USER_WINDOW_RECT_BYTES];
    request[..USER_MESSAGE_BYTES].copy_from_slice(&message.to_bytes());
    for (field, value) in request[USER_MESSAGE_BYTES..].chunks_exact_mut(4)
        .zip([source.id, 0, point.x as u32, point.y as u32])
    {
        field.copy_from_slice(&value.to_le_bytes());
    }
    call_session(user, &request).map(|_| ()).map_err(window_query_error)
}

fn call_session_with_display(
    user: &mut User, request: &[u8], display: Option<(&mut Gdi<'_>, DcHandle)>,
) -> Result<i32, Error> {
    let incoming = SentMessageSource::open(user)?;
    let call = SendFile::open(O_RDWR)?;
    call.write(request)?;
    wait_for_call(user, &incoming, &call, display)
}

pub(super) fn call_text(user: &mut User, request: &[u8], output: &mut [u8]) -> Result<usize, Error> {
    let mut reply = [0; USER_RESULT_BYTES + USER_WINDOW_TEXT_BYTES];
    let name = call_payload(user, request, &mut reply[..USER_RESULT_BYTES + output.len()], None)?;
    if output.is_empty() && name.is_empty() {
        return Ok(0);
    }
    let text = name.strip_suffix(&[0]).ok_or(Error::WindowSession(EIO))?;
    if text.contains(&0) || name.len() > output.len() {
        return Err(Error::WindowSession(EIO));
    }
    output[..name.len()].copy_from_slice(name);
    Ok(text.len())
}

fn call_payload<'a>(
    user: &mut User, request: &[u8], reply: &'a mut [u8], display: Option<(&mut Gdi<'_>, DcHandle)>,
) -> Result<&'a [u8], Error> {
    let incoming = SentMessageSource::open(user)?;
    let call = SendFile::open(O_RDWR)?;
    call.write(request)?;
    let length = wait_for_reply(user, &incoming, &call, reply, display)?;
    let (header, payload) = reply[..length].split_at_checked(USER_RESULT_BYTES).ok_or(Error::WindowSession(EIO))?;
    read_result(header)?;
    Ok(payload)
}

fn write_words(token: u32, coordinates: &[i32]) -> Result<bool, Error> {
    let mut packet = [0; USER_REPLY_BYTES + USER_CHILD_SLOTS * 4];
    let packet = &mut packet[..USER_REPLY_BYTES + core::mem::size_of_val(coordinates)];
    packet[..4].copy_from_slice(&token.to_le_bytes());
    for (field, value) in packet[USER_REPLY_BYTES..].chunks_exact_mut(4).zip(coordinates) {
        field.copy_from_slice(&value.to_le_bytes());
    }
    write_reply(packet)
}

pub(super) fn write_text(token: u32, capacity: usize, name: &[u8]) -> Result<usize, Error> {
    if capacity == 0 {
        return Ok(0);
    }
    if capacity > USER_WINDOW_TEXT_BYTES {
        return Err(Error::InvalidParameter);
    }
    let length = name.iter().position(|&byte| byte == 0).unwrap_or(name.len()).min(capacity - 1);
    let mut request = [0; USER_REPLY_BYTES + USER_WINDOW_TEXT_BYTES];
    request[..4].copy_from_slice(&token.to_le_bytes());
    request[USER_REPLY_BYTES..USER_REPLY_BYTES + length].copy_from_slice(&name[..length]);
    SendFile::open(O_WRONLY)?.write(&request[..USER_REPLY_BYTES + length + 1])?;
    Ok(length)
}

pub(super) fn call_clipboard_paint(user: &mut User, request: &[u8], output: &mut [u8]) -> Result<usize, Error> {
    let incoming = SentMessageSource::open(user)?;
    let call = SendFile::open(O_RDWR)?;
    call.write(request)?;
    let mut reply = [0; USER_CLIPBOARD_PAINT_RESULT_BYTES];
    let length = wait_for_reply(user, &incoming, &call, &mut reply, None)?;
    let (header, body) = reply[..length].split_at_checked(USER_RESULT_BYTES).ok_or(Error::WindowSession(EIO))?;
    read_result(header)?;
    let size = u32::from_le_bytes(body.try_into().map_err(|_| Error::WindowSession(EIO))?) as usize;
    let output = output.get_mut(..size).ok_or(Error::WindowSession(EIO))?;
    if super::read_reply(call.0, output).map_err(Error::WindowSession)? != size {
        return Err(Error::WindowSession(EIO));
    }
    Ok(size)
}

pub(super) fn write_clipboard_paint(token: u32, bytes: &[u8]) -> Result<(), Error> {
    const CHUNK_BYTES: usize = 2048;
    if bytes.is_empty() || bytes.len() > USER_CLIPBOARD_PAINT_MAX {
        return Err(Error::InvalidParameter);
    }
    let mut request = [0; USER_REPLY_BYTES + CHUNK_BYTES];
    request[..4].copy_from_slice(&token.to_le_bytes());
    request[8..USER_REPLY_BYTES].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
    for (index, chunk) in bytes.chunks(CHUNK_BYTES).enumerate() {
        request[4..8].copy_from_slice(&((index * CHUNK_BYTES) as u32).to_le_bytes());
        let length = USER_REPLY_BYTES + chunk.len();
        request[USER_REPLY_BYTES..length].copy_from_slice(chunk);
        SendFile::open(O_WRONLY)?.write(&request[..length])?;
    }
    Ok(())
}

pub(super) fn release_window_session(mut release: WindowRelease<'_>, window: u32) -> Result<(), Error> {
    let desktop = release.desktop()?;
    let call = SendFile::open(O_RDWR)?;
    let refresh_system_modal = release.refresh_system_modal();
    let mut request = [0; USER_WINDOW_RELEASE_BYTES];
    request[..4].copy_from_slice(&window.to_le_bytes());
    request[4..8].copy_from_slice(&desktop.id.to_le_bytes());
    request[8..].copy_from_slice(&USER_WINDOW_RELEASE.to_le_bytes());
    call.write(&request)?;
    let user = release.commit();
    if refresh_system_modal {
        if let Ok(current) = super::window_session::get_session_system_modal() {
            user.receive_session_system_modal(current);
        }
    }
    if let Ok(incoming) = SentMessageSource::open(user) {
        let _ = wait_for_call(user, &incoming, &call, None);
    }
    Ok(())
}

pub(super) fn close_clipboard_session(
    user: &mut User, lease: u32, close: impl FnOnce() -> Result<(), u32>,
) -> Result<(), Error> {
    let incoming = SentMessageSource::open(user)?;
    let call = SendFile::open(O_RDWR)?;
    match call.write(&lease.to_le_bytes()) {
        // An inherited descriptor keeps POSIX close semantics for the other process.
        Err(Error::WindowSession(EPERM)) => return close().map_err(Error::WindowSession),
        result => result?,
    }
    close().map_err(Error::WindowSession)?;
    wait_for_clipboard_notification(user, &incoming, &call)
}

pub(super) fn empty_clipboard_session(user: &mut User, lease: u32) -> Result<(), Error> {
    let incoming = SentMessageSource::open(user)?;
    let call = SendFile::open(O_RDWR)?;
    let [a, b, c, d] = lease.to_le_bytes();
    call.write(&[a, b, c, d, CLIPBOARD_EMPTY_START])?;
    wait_for_clipboard_notification(user, &incoming, &call)?;
    call.write(&[a, b, c, d, CLIPBOARD_EMPTY_FINISH])
}

fn wait_for_clipboard_notification(user: &mut User, incoming: &SentMessageSource, call: &SendFile) -> Result<(), Error> {
    match wait_for_call(user, incoming, call, None) {
        Ok(_) | Err(Error::InvalidWindow | Error::WindowSession(ENOENT | ESRCH)) => Ok(()),
        Err(error) => Err(error),
    }
}

fn wait_for_call(
    user: &mut User, incoming: &SentMessageSource, call: &SendFile, display: Option<(&mut Gdi<'_>, DcHandle)>,
) -> Result<i32, Error> {
    let mut reply = [0; USER_MESSAGE_BYTES + USER_CLIPBOARD_RECT_BYTES];
    let length = wait_for_reply(user, incoming, call, &mut reply, display)?;
    if length == USER_RESULT_BYTES {
        return read_result(&reply[..length]);
    }
    let (target, message) = decode_message(incoming.process, &reply[..length])?;
    user.dispatch_local_sent_message(target, message)
}

fn read_result(header: &[u8]) -> Result<i32, Error> {
    let errno = u32::from_le_bytes(header[..4].try_into().unwrap());
    let result = i32::from_le_bytes(header[4..].try_into().unwrap());
    if errno == 0 { Ok(result) } else { Err(Error::WindowSession(errno)) }
}

fn wait_for_reply(
    user: &mut User, incoming: &SentMessageSource, call: &SendFile, reply: &mut [u8],
    mut display: Option<(&mut Gdi<'_>, DcHandle)>,
) -> Result<usize, Error> {
    let mut fds = [PollFd::new(call.0, POLLIN), PollFd::new(incoming.fd(), POLLIN)];
    loop {
        poll(&mut fds, -1).map_err(Error::WindowSession)?;
        if fds[0].revents & POLLIN != 0 {
            match read(call.0, reply) {
                Ok(length) => return Ok(length),
                Err(EAGAIN) => continue,
                Err(errno) => return Err(Error::WindowSession(errno)),
            }
        }
        if fds[1].revents & POLLIN != 0 {
            let surface = display.as_mut().map(|(gdi, dc)| (&mut **gdi, *dc));
            incoming.dispatch_call(user, surface)?;
        } else if fds.iter().any(|fd| fd.revents != 0) {
            return Err(Error::WindowSession(EIO));
        }
    }
}

fn decode_message(process: u32, bytes: &[u8]) -> Result<(SessionWindow, Message), Error> {
    let (header, payload) = bytes.split_at_checked(USER_MESSAGE_BYTES).ok_or(Error::WindowSession(EIO))?;
    let header = SessionMessage::from_bytes(header.try_into().unwrap());
    if header.process != process {
        return Err(Error::WindowSession(EIO));
    }
    let mut message = Message::application(header.id, header.wparam, header.lparam);
    match (header.id, payload.len()) {
        (dcpu32_user::ninep::USER_SIZE_BOX_COMMAND, USER_WINDOW_RECT_BYTES)
            if matches!(message.wparam, 0xf004 | 0xf034) && message.lparam == 0 =>
        {
            let [id, process, x, y] = core::array::from_fn(|i| {
                u32::from_le_bytes(payload[i * 4..i * 4 + 4].try_into().unwrap())
            });
            message.id = dcpu32_win_user::WM_SYSCOMMAND;
            message.session_source_window = Some(SessionWindow { id, process });
            message.screen_point = Point::new(x as i32, y as i32);
        }
        (WM_SIZECLIPBOARD | WM_PAINTCLIPBOARD, USER_CLIPBOARD_RECT_BYTES) => {
            let [left, top, right, bottom] = core::array::from_fn(|i| {
                i32::from_le_bytes(payload[i * 4..i * 4 + 4].try_into().unwrap())
            });
            message.clipboard_rect = Some(Rect::new(left, top, right, bottom));
        }
        (USER_SET_WINDOW_TEXT | USER_REPLACE_EDIT_SELECTION | USER_ADD_LISTBOX_STRING, len)
            if len == message.wparam as usize && len <= MAX_EDIT_BYTES && message.lparam == 0 => (),
        (USER_SELECT_LISTBOX_STRING | USER_INSERT_LISTBOX_STRING, len)
            if len == message.wparam as usize && len <= MAX_EDIT_BYTES => (),
        (USER_SET_WINDOW_TEXT | USER_REPLACE_EDIT_SELECTION | USER_SELECT_LISTBOX_STRING
            | USER_ADD_LISTBOX_STRING | USER_INSERT_LISTBOX_STRING, _) => return Err(Error::WindowSession(EIO)),
        (USER_SET_EDIT_RECT, USER_WINDOW_RECT_BYTES) if message.wparam <= 1 && message.lparam == 0 => (),
        (USER_SET_EDIT_RECT, _) => return Err(Error::WindowSession(EIO)),
        (USER_UPDATE_WINDOW, 0 | USER_WINDOW_RECT_BYTES)
            if message.wparam & !USER_UPDATE_FLAGS == 0 && message.lparam == 0 => (),
        (USER_UPDATE_WINDOW, _) => return Err(Error::WindowSession(EIO)),
        (USER_REFRESH_WINDOW_TREE, 0) if message.wparam == 0 && message.lparam == 0 => (),
        (USER_REFRESH_WINDOW_TREE, _) => return Err(Error::WindowSession(EIO)),
        (id, 0) if !matches!(id, WM_SIZECLIPBOARD | WM_PAINTCLIPBOARD) => (),
        _ => return Err(Error::WindowSession(EIO)),
    }
    Ok((SessionWindow { process, id: header.window }, message))
}

fn send_reply(token: u32, result: Result<i32, Error>) -> Result<bool, Error> {
    let (errno, result) = match result {
        Ok(value) => (0, value),
        Err(Error::InvalidWindow) => (ENOENT, 0),
        Err(Error::WindowSession(errno)) => (errno, 0),
        Err(_) => (EINVAL, 0),
    };
    let mut bytes = [0; USER_REPLY_BYTES];
    bytes[..4].copy_from_slice(&token.to_le_bytes());
    bytes[4..8].copy_from_slice(&errno.to_le_bytes());
    bytes[8..].copy_from_slice(&result.to_le_bytes());
    write_reply(&bytes)
}

fn write_reply(bytes: &[u8]) -> Result<bool, Error> {
    match SendFile::open(O_WRONLY)?.write(bytes) {
        Err(Error::WindowSession(ENOENT)) => Ok(false),
        result => result.map(|()| true),
    }
}

struct SendFile(i32);

impl SendFile {
    fn open(mode: u32) -> Result<Self, Error> {
        open(USER_SEND_PATH, mode | O_CLOEXEC).map(Self).map_err(Error::WindowSession)
    }

    fn write(&self, bytes: &[u8]) -> Result<(), Error> {
        if write(self.0, bytes).map_err(Error::WindowSession)? != bytes.len() {
            return Err(Error::WindowSession(EIO));
        }
        Ok(())
    }
}

impl Drop for SendFile {
    fn drop(&mut self) {
        let _ = close(self.0);
    }
}
