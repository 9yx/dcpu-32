use dcpu32_user::{
    close, getpid,
    ninep::{
        PostedSessionMessage, SessionControlSource, SessionInput, SessionMessage, POSTED_USER_MESSAGE_BYTES, SESSION_KEY_BYTES,
        USER_CONTROL_COMMAND, USER_MESSAGE_BYTES, USER_POST_CONTROL_SOURCE_BYTES,
    USER_CAPTURE_PATH, USER_CARET_BLINK_BYTES, USER_CARET_BLINK_PATH, USER_CARET_PATH, USER_MOUSE_SWAP_PATH,
        USER_DOUBLE_CLICK_PATH, USER_EVENT_PATH, USER_POST_QUEUE_BYTES, USER_POST_QUEUE_RESERVE, USER_FOCUS_PATH, USER_SYSTEM_MODAL_PATH, USER_SYSTEM_MODAL_REPLACE_BYTES, USER_SYSTEM_MODAL_TRANSFER_BYTES, USER_INPUT_PATH, USER_KEYBOARD_PATH, USER_POINTER_MOVE, USER_POINTER_PATH,
        USER_APPLICATION_TIMER_SLOTS, USER_TIMER_CLOCK_BYTES, USER_TIMER_CLOCK_PATH, USER_TIMER_CONTROL_PATH,
        USER_TIMER_MISSING, USER_TIMER_SLOTS, USER_TIMER_UPDATE_BYTES,
        USER_TOP_LEVEL_TILE_ORIGINS, USER_TOP_LEVEL_TILE, USER_TOP_LEVEL_BOUNDS, USER_TOP_LEVEL_BOUNDS_BYTES, USER_TOP_LEVEL_CUSTOM_TEXT, USER_TOP_LEVEL_NAMED,
        USER_TOP_LEVEL_PATH, USER_TOP_LEVEL_RAISE,
        USER_TOP_LEVEL_SNAPSHOT_BYTES, USER_TOP_LEVEL_TEXT, USER_TOP_LEVEL_TEXT_RECORD_BYTES,
        USER_WINDOW_CANDIDATE_BYTES, USER_WINDOW_CAPTION_BYTES, USER_WINDOW_CLASS_BYTES, USER_WINDOW_FIND_POINT,
        USER_CLASS_RECORD_BYTES, USER_CLASS_SNAPSHOT_CLEAR, USER_CLASS_SNAPSHOT_LIMIT, USER_WINDOW_FIND_CANDIDATES, USER_WINDOW_FIND_LONG_CLASS, MESSAGE_NAME_MAX, USER_WINDOW_FIND_OEM_CLASS, USER_WINDOW_FIND_PATH, USER_WINDOW_FIND_REPLY_BYTES,
        USER_WINDOW_NAME_WILDCARD, USER_WINDOW_PATH,
    },
    open, read, write, EAGAIN, EBUSY, EIO, EINVAL, ENOENT, EPERM, O_CLOEXEC, O_RDONLY, O_RDWR, O_WRONLY,
};
use dcpu32_win_user::{
    fold_window_caption_byte, CaretSessionUpdate, ClassSelector, Error, KeyModifiers, Point, PointerPositions, PointerSession, PostedQueueSession, Rect, SessionTopLevelWindow, SessionWindow, SystemModalUpdate, TimerRegistration, TimerSession, TopLevelGroup, User,
    Message, ScrollOrientation, WindowHandle, WindowRelease, WindowSession, FIND_WINDOW_TEXT_BUFFER_BYTES, INTEGER_ATOM_NAME_BYTES,
    MAX_WINDOWS, WM_RENDERALLFORMATS,
};

const _: () = assert!(dcpu32_user::ninep::USER_PROPERTY_ATOM_PROCESS_LIMIT == dcpu32_win_user::MAX_PROPERTIES);
const _: () = assert!(USER_CLASS_SNAPSHOT_LIMIT == dcpu32_win_user::MAX_CLASSES);
const _: () = assert!(USER_APPLICATION_TIMER_SLOTS == dcpu32_win_user::APPLICATION_TIMER_SLOTS);
const _: () = assert!(USER_TIMER_SLOTS == dcpu32_win_user::TIMER_SLOTS);

pub const fn timer_session() -> TimerSession {
    TimerSession { process: session_process, occupied: occupied_timer_slots, update: update_timer, cancel: cancel_timer }
}

fn session_process() -> Result<u32, Error> {
    getpid().map_err(Error::WindowSession)
}

fn occupied_timer_slots() -> Result<u32, Error> {
    crate::io::input(USER_TIMER_CONTROL_PATH, |fd| {
        let mut bytes = [0; 4];
        if super::read_reply(fd, &mut bytes)? != bytes.len() {
            return Err(EIO);
        }
        Ok(u32::from_le_bytes(bytes))
    }).map_err(Error::WindowSession)
}

fn update_timer(timer: TimerRegistration, active: bool) -> Result<bool, Error> {
    if session_process()? != timer.owner.process {
        return if active { Err(Error::WindowSession(EPERM)) } else { Ok(true) };
    }
    let request = timer_request(timer, active);
    let fd = open(USER_TIMER_CONTROL_PATH, O_WRONLY | O_CLOEXEC).map_err(Error::WindowSession)?;
    let result = write(fd, &request);
    let _ = close(fd);
    match result {
        Ok(count) if count == request.len() => Ok(true),
        Ok(_) => Err(Error::WindowSession(EIO)),
        Err(EAGAIN) if active => Ok(false),
        Err(error) => Err(Error::WindowSession(error)),
    }
}

fn cancel_timer(timer: TimerRegistration, commit: &mut dyn FnMut()) -> Result<Option<u32>, Error> {
    if session_process()? != timer.owner.process {
        return Err(Error::WindowSession(EPERM));
    }
    let request = timer_request(timer, false);
    let fd = open(USER_TIMER_CONTROL_PATH, O_RDWR | O_CLOEXEC).map_err(Error::WindowSession)?;
    let result = (|| {
        if write(fd, &request)? != request.len() {
            return Err(EIO);
        }
        commit();
        let mut bytes = [0; 4];
        if super::read_reply(fd, &mut bytes)? != bytes.len() {
            return Err(EIO);
        }
        let boundary = u32::from_le_bytes(bytes);
        match boundary {
            USER_TIMER_MISSING => Ok(None),
            value if value <= USER_TIMER_SLOTS as u32 => Ok(Some(value)),
            _ => Err(EIO),
        }
    })();
    let _ = close(fd);
    result.map_err(Error::WindowSession)
}

fn timer_request(timer: TimerRegistration, active: bool) -> [u8; USER_TIMER_UPDATE_BYTES] {
    let mut request = [0; USER_TIMER_UPDATE_BYTES];
    request[..3].copy_from_slice(&[u8::from(active), timer.slot, u8::from(timer.system)]);
    request[3..7].copy_from_slice(&timer.owner.id.to_le_bytes());
    request[7..].copy_from_slice(&timer.id.to_le_bytes());
    request
}

pub const fn window_session() -> WindowSession {
    WindowSession {
        process: session_process,
        acquire,
        publish_structural_parent,
        publish_popup_owner,
        publish_window_relation,
        read_parent_client: super::sent_messages::session_dialog_parent_bounds,
        notify_popup_owner_visibility,
        raise_child,
        publish_client_bounds,
        publish_child_pointer_bounds,
        update_property_atom,
        publish_classes,
        publish_top_level,
        update_focus,
        capture_owner: get_session_capture,
        update_capture,
        update_system_modal,
        caret_position: get_session_caret_pos,
        update_caret,
        send_broadcast: super::sent_messages::send_broadcast,
        send_size_box_command: super::sent_messages::send_size_box_command,
        prepare_release,
        release,
    }
}

fn raise_child(window: SessionWindow) -> Result<(), Error> {
    let mut request = [0; 5];
    request[0] = dcpu32_user::ninep::USER_CHILD_RAISE;
    request[1..].copy_from_slice(&window.id.to_le_bytes());
    write_window_identity(&request)
}

pub const fn pointer_session() -> PointerSession {
    PointerSession { positions: read_pointer_positions, update: update_pointer_position, clip: update_pointer_clip }
}

fn read_pointer_positions() -> Result<PointerPositions, Error> {
    crate::io::input(USER_POINTER_PATH, |fd| {
        let mut bytes = [0; 17];
        let mouse_present = match (super::read_reply(fd, &mut bytes)?, bytes[16]) {
            (16, _) => None,
            (17, value @ (0 | 1)) => Some(value != 0),
            _ => return Err(EIO),
        };
        let point = |offset| Point::new(
            i32::from_le_bytes(bytes[offset..offset+4].try_into().unwrap()),
            i32::from_le_bytes(bytes[offset+4..offset+8].try_into().unwrap()),
        );
        Ok(PointerPositions { current: point(0), routed: point(8), mouse_present })
    }).map_err(Error::WindowSession)
}

fn update_pointer_position(point: Point) -> Result<(), Error> {
    let mut bytes = [0; 9];
    bytes[..4].copy_from_slice(&point.x.to_le_bytes());
    bytes[4..8].copy_from_slice(&point.y.to_le_bytes());
    bytes[8] = USER_POINTER_MOVE;
    write_pointer(&bytes)
}

fn update_pointer_clip(rect: Rect) -> Result<(), Error> {
    let mut bytes = [0; 16];
    for (field, value) in bytes.chunks_exact_mut(4).zip([rect.left, rect.top, rect.right, rect.bottom]) {
        field.copy_from_slice(&value.to_le_bytes());
    }
    write_pointer(&bytes)
}

fn write_pointer(bytes: &[u8]) -> Result<(), Error> {
    let fd = open(USER_POINTER_PATH, O_WRONLY | O_CLOEXEC).map_err(Error::WindowSession)?;
    let result = write(fd, bytes).and_then(|count| if count == bytes.len() { Ok(()) } else { Err(EIO) });
    let _ = close(fd);
    result.map_err(Error::WindowSession)
}

/// Visit the graphical session's top-level windows. Return false on early stop.
/// The initial snapshot controls order and membership. A window removed by a
/// callback is skipped when its turn arrives, and new windows wait for the next walk.
pub fn enum_session_windows(
    user: &mut User,
    parameter: i32,
    mut visit: impl FnMut(&mut User, SessionWindow, i32) -> bool,
) -> Result<bool, Error> {
    let mut snapshot = [0; USER_TOP_LEVEL_SNAPSHOT_BYTES];
    let windows = ordered_session_windows(user, &mut snapshot)?;
    let mut current = [0; USER_TOP_LEVEL_SNAPSHOT_BYTES];
    for (index, window) in windows.enumerate() {
        if index != 0 && !read_session_window_records(&mut current)?
            .iter().map(top_level_identity).any(|identity| identity == window)
        {
            continue;
        }
        if !visit(user, window, parameter) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Check the visible popup group in the graphical session's top-level snapshot.
pub fn any_session_popup(user: &mut User) -> Result<bool, Error> {
    user.sync_session_top_level()?;
    let mut snapshot = [0; USER_TOP_LEVEL_SNAPSHOT_BYTES];
    Ok(read_session_window_records(&mut snapshot)?
        .iter().any(|record| top_level_record(record)[2] == TopLevelGroup::Popup as u32))
}

pub fn session_layout_counts(user: &mut User) -> Result<(u32, u32), Error> {
    user.sync_session_top_level()?;
    let bytes = crate::io::input(dcpu32_user::ninep::USER_LAYOUT_COUNTS_PATH, |fd| {
        let mut bytes = [0; 8];
        if super::read_reply(fd, &mut bytes)? != bytes.len() {
            return Err(EIO);
        }
        Ok(bytes)
    }).map_err(Error::WindowSession)?;
    let (tiles, ordinary) = bytes.split_at(4);
    Ok((
        u32::from_le_bytes(tiles.try_into().unwrap()),
        u32::from_le_bytes(ordinary.try_into().unwrap()),
    ))
}

pub const fn system_menu_session() -> dcpu32_win_user::SystemMenuSession {
    dcpu32_win_user::SystemMenuSession {
        with_workspace: system_menu_workspace,
        read_order: read_system_menu_order,
        read_tree: read_system_menu_tree,
        write_payload: write_system_menu_payload,
        edit_order: edit_system_menu_order,
        read_flags: read_system_menu_flags,
        replace_flags: replace_system_menu_flags,
        read_items: read_system_menu_items,
        replace_item: replace_system_menu_item,
        remove_item: remove_system_menu_item,
        replace_command: replace_system_menu_command,
    }
}

fn system_menu_workspace(operation: &mut dyn FnMut(&mut [u8])) -> Result<(), Error> {
    use dcpu32_user::ninep::USER_SYSTEM_MENU_MAX_PAYLOAD;
    use dcpu32_user::vm::{mmap, munmap, MAP_ANONYMOUS, MAP_PRIVATE, PROT_READ, PROT_WRITE};

    let length = USER_SYSTEM_MENU_MAX_PAYLOAD;
    // The kernel chooses an unused range for the private anonymous mapping.
    let address = unsafe {
        mmap(core::ptr::null_mut(), length, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0)
    }.map_err(Error::WindowSession)?;
    if address.is_null() {
        return Err(Error::WindowSession(EIO));
    }
    // The mapping is zeroed and writable, and the callback only borrows it for this call.
    operation(unsafe { core::slice::from_raw_parts_mut(address, length) });
    unsafe { munmap(address, length) }.map_err(Error::WindowSession)
}

const SYSTEM_MENU_RECORD_BYTES: usize = 14 + dcpu32_win_user::SYSTEM_MENU_LABEL_BYTES;

fn system_menu_order_path(child: bool) -> &'static [u8] {
    if child { b"/dev/usermenuchildorder" } else { b"/dev/usermenutoporder" }
}

fn read_system_menu_order(child: bool) -> Result<dcpu32_win_user::SystemMenuOrder, Error> {
    use dcpu32_win_user::{SystemMenuEntry, SYSTEM_MENU_FLAG_COUNT, SYSTEM_MENU_MAX_ITEMS};
    let mut bytes = [0; SYSTEM_MENU_MAX_ITEMS * SYSTEM_MENU_RECORD_BYTES];
    let len = crate::io::input(system_menu_order_path(child), |fd| super::read_reply(fd, &mut bytes))
        .map_err(Error::WindowSession)?;
    let (records, remainder) = bytes[..len].as_chunks::<SYSTEM_MENU_RECORD_BYTES>();
    if !remainder.is_empty() {
        return Err(Error::WindowSession(EIO));
    }
    let mut entries = [None; SYSTEM_MENU_MAX_ITEMS];
    for (index, record) in records.iter().enumerate() {
        let id = u32::from_le_bytes(record[..4].try_into().unwrap());
        let item = decode_system_menu_item(&record[4..])?;
        if item.removed || (id as usize >= SYSTEM_MENU_FLAG_COUNT && item.command.is_none() && item.tree_id.is_none() && item.bitmap.is_none())
            || entries[..index].iter().flatten().any(|entry: &SystemMenuEntry| entry.id == id)
        {
            return Err(Error::WindowSession(EIO));
        }
        entries[index] = Some(SystemMenuEntry { id, item });
    }
    Ok(entries)
}

fn read_system_menu_tree(id: u32, output: &mut [u8]) -> Result<Option<usize>, Error> {
    const PREFIX: &[u8] = b"/dev/usermenutrees/";
    let mut decimal = [0; 20];
    let name = crate::io::number(u64::from(id), &mut decimal);
    let mut path = [0; PREFIX.len() + 10];
    path[..PREFIX.len()].copy_from_slice(PREFIX);
    let len = PREFIX.len() + name.len();
    path[PREFIX.len()..len].copy_from_slice(name);
    match crate::io::input(&path[..len], |fd| super::read_reply(fd, output)) {
        Ok(len) => Ok(Some(len)),
        Err(dcpu32_user::ENOENT) => Ok(None),
        Err(errno) => Err(Error::WindowSession(errno)),
    }
}

fn write_system_menu_payload(
    child: bool, edit: dcpu32_win_user::SystemMenuTreeEdit, kind: dcpu32_win_user::SystemMenuPayload,
    flags: u32, label: &[u8], payload: &[u8],
) -> Result<(u32, u32), Error> {
    use dcpu32_win_user::{SystemMenuPayload, SystemMenuTreeEdit};
    use dcpu32_user::ninep::{USER_SYSTEM_MENU_MAX_PAYLOAD, USER_SYSTEM_MENU_MAX_WRITE, USER_SYSTEM_MENU_UPLOAD};
    let mut request = [0; USER_SYSTEM_MENU_MAX_WRITE];
    let (id, fields) = match edit {
        SystemMenuTreeEdit::Insert(before) => (before.unwrap_or(u32::MAX), 5),
        SystemMenuTreeEdit::Replace(previous) => {
            request[0] = 3;
            write_expected_menu_item(&mut request[5..14], previous.item);
            (previous.id, 14)
        }
    };
    let body = fields + 10;
    if label.len() > dcpu32_win_user::SYSTEM_MENU_LABEL_BYTES || payload.is_empty()
        || payload.len() > USER_SYSTEM_MENU_MAX_PAYLOAD
    {
        return Err(Error::Capacity);
    }
    let header_len = body + label.len();
    let len = header_len + payload.len();
    request[1..5].copy_from_slice(&id.to_le_bytes());
    request[fields..fields + 4].copy_from_slice(&flags.to_le_bytes());
    request[fields + 4] = match kind {
        SystemMenuPayload::Tree => 4,
        SystemMenuPayload::BitmapCommand => 5,
        SystemMenuPayload::BitmapPopup => 6,
    };
    request[body - 1] = label.len() as u8;
    request[body..header_len].copy_from_slice(label);

    let fd = open(system_menu_order_path(child), O_RDWR | O_CLOEXEC).map_err(Error::WindowSession)?;
    let result = (|| {
        if len <= USER_SYSTEM_MENU_MAX_WRITE {
            request[header_len..len].copy_from_slice(payload);
            if write(fd, &request[..len])? != len {
                return Err(EIO);
            }
        } else {
            let [a, b, c, d] = (len as u32).to_le_bytes();
            crate::io::write_all(fd, &[USER_SYSTEM_MENU_UPLOAD, a, b, c, d])?;
            crate::io::write_all(fd, &request[..header_len])?;
            for chunk in payload.chunks(USER_SYSTEM_MENU_MAX_WRITE) {
                crate::io::write_all(fd, chunk)?;
            }
        }
        let mut reply = [0; 8];
        if super::read_reply(fd, &mut reply)? != reply.len() {
            return Err(EIO);
        }
        let row = u32::from_le_bytes(reply[..4].try_into().unwrap());
        let tree = u32::from_le_bytes(reply[4..].try_into().unwrap());
        let valid_row = match edit {
            SystemMenuTreeEdit::Insert(_) => row as usize >= dcpu32_win_user::SYSTEM_MENU_FLAG_COUNT,
            SystemMenuTreeEdit::Replace(previous) => row == previous.id,
        };
        if !valid_row || tree == 0 {
            return Err(EIO);
        }
        Ok((row, tree))
    })();
    let closed = close(fd);
    result.and_then(|value| closed.map(|()| value)).map_err(Error::WindowSession)
}

fn write_expected_menu_item(fields: &mut [u8], item: dcpu32_win_user::SystemMenuItem) {
    fields[..4].copy_from_slice(&item.flags.to_le_bytes());
    let kind = if let Some(asset) = item.bitmap {
        use dcpu32_win_user::SystemMenuBitmap;
        let (tag, id) = match asset {
            SystemMenuBitmap::Command(id) => (5, id),
            SystemMenuBitmap::Popup(id) => (6, id),
        };
        let [a, b, c, d] = id.to_le_bytes();
        [tag, a, b, c, d]
    } else if let Some(id) = item.tree_id {
        let [a, b, c, d] = id.to_le_bytes();
        [4, a, b, c, d]
    } else {
        encode_system_menu_command(item.command)
    };
    fields[4..].copy_from_slice(&kind);
}

fn edit_system_menu_order(child: bool, edit: dcpu32_win_user::SystemMenuEdit<'_>) -> Result<bool, Error> {
    use dcpu32_win_user::SystemMenuEdit;
    let mut bytes = [0; 23 + dcpu32_win_user::SYSTEM_MENU_LABEL_BYTES];
    let (op, id, fields, label) = match edit {
        SystemMenuEdit::Insert(before, kind, flags, label) => {
            bytes[5..9].copy_from_slice(&flags.to_le_bytes());
            bytes[9..14].copy_from_slice(&encode_system_menu_command(Some(kind)));
            (0, before.unwrap_or(u32::MAX), 14, label)
        }
        SystemMenuEdit::Remove(id) => (1, id, 5, &b""[..]),
        SystemMenuEdit::Flags(id, previous, next) => {
            bytes[5..9].copy_from_slice(&previous.to_le_bytes());
            bytes[9..13].copy_from_slice(&next.to_le_bytes());
            (2, id, 13, &b""[..])
        }
        SystemMenuEdit::Replace(previous, kind, flags, label) => {
            write_expected_menu_item(&mut bytes[5..14], previous.item);
            bytes[14..18].copy_from_slice(&flags.to_le_bytes());
            bytes[18..23].copy_from_slice(&encode_system_menu_command(Some(kind)));
            (3, previous.id, 23, label)
        }
    };
    if label.len() > dcpu32_win_user::SYSTEM_MENU_LABEL_BYTES {
        return Err(Error::InvalidParameter);
    }
    bytes[0] = op;
    bytes[1..5].copy_from_slice(&id.to_le_bytes());
    let len = fields + label.len();
    bytes[fields..len].copy_from_slice(label);
    let fd = open(system_menu_order_path(child), O_WRONLY | O_CLOEXEC).map_err(Error::WindowSession)?;
    let result = match write(fd, &bytes[..len]) {
        Ok(count) if count == len => Ok(true),
        Ok(_) => Err(Error::WindowSession(EIO)),
        Err(EAGAIN) => Ok(false),
        Err(errno) => Err(Error::WindowSession(errno)),
    };
    let closed = close(fd).map_err(Error::WindowSession);
    result.and_then(|value| closed.map(|()| value))
}

fn read_system_menu_flags() -> Result<[u32; dcpu32_win_user::SYSTEM_MENU_FLAG_COUNT], Error> {
    crate::io::input(dcpu32_user::ninep::USER_SYSTEM_MENU_FLAGS_PATH, |fd| {
        let mut bytes = [0; dcpu32_win_user::SYSTEM_MENU_FLAG_COUNT * 4];
        if super::read_reply(fd, &mut bytes)? != bytes.len() {
            return Err(EIO);
        }
        let (fields, _) = bytes.as_chunks::<4>();
        Ok(core::array::from_fn(|index| u32::from_le_bytes(fields[index])))
    }).map_err(Error::WindowSession)
}

fn replace_system_menu_flags(index: usize, previous: u32, next: u32) -> Result<bool, Error> {
    replace_system_menu_value(dcpu32_user::ninep::USER_SYSTEM_MENU_FLAGS_PATH, index, previous, next, None, b"")
}

fn read_system_menu_items() -> Result<[dcpu32_win_user::SystemMenuItem; dcpu32_win_user::SYSTEM_MENU_FLAG_COUNT], Error> {
    use dcpu32_win_user::{SystemMenuItem, SYSTEM_MENU_FLAG_COUNT};
    const RECORD_BYTES: usize = SYSTEM_MENU_RECORD_BYTES - 4;
    let bytes = crate::io::input(dcpu32_user::ninep::USER_SYSTEM_MENU_COMMANDS_PATH, |fd| {
        let mut bytes = [0; SYSTEM_MENU_FLAG_COUNT * RECORD_BYTES];
        if super::read_reply(fd, &mut bytes)? != bytes.len() {
            return Err(EIO);
        }
        Ok(bytes)
    }).map_err(Error::WindowSession)?;
    let mut items = [SystemMenuItem::EMPTY; SYSTEM_MENU_FLAG_COUNT];
    for (item, record) in items.iter_mut().zip(bytes.chunks_exact(RECORD_BYTES)) {
        *item = decode_system_menu_item(record)?;
    }
    Ok(items)
}

fn decode_system_menu_item(record: &[u8]) -> Result<dcpu32_win_user::SystemMenuItem, Error> {
    use dcpu32_win_user::{SystemMenuCommand, SystemMenuItem, SYSTEM_MENU_LABEL_BYTES};
    const ITEM_BYTES: usize = 5 + SYSTEM_MENU_LABEL_BYTES;
    let flags = u32::from_le_bytes(record[..4].try_into().unwrap());
    let label = match record[4] {
        0xfe => return Ok(SystemMenuItem::REMOVED),
        u8::MAX => None,
        count => Some(record[5..ITEM_BYTES].get(..usize::from(count)).ok_or(Error::WindowSession(EIO))?),
    };
    let mut item = SystemMenuItem::new(flags, label)?;
    let id = u32::from_le_bytes(record[ITEM_BYTES + 1..].try_into().unwrap());
    item.command = match (record[ITEM_BYTES], id) {
        (0, 0) => None,
        (1, id) => Some(SystemMenuCommand::Command(id)),
        (2, 0) => Some(SystemMenuCommand::Separator),
        (3, id) => Some(SystemMenuCommand::SeparatorWithId(id)),
        (4, id) if id != 0 => {
            item.tree_id = Some(id);
            None
        }
        (5 | 6, id) if id != 0 => {
            use dcpu32_win_user::SystemMenuBitmap;
            item.bitmap = Some(if record[ITEM_BYTES] == 5 {
                SystemMenuBitmap::Command(id)
            } else {
                SystemMenuBitmap::Popup(id)
            });
            None
        }
        _ => return Err(Error::WindowSession(EIO)),
    };
    Ok(item)
}

fn replace_system_menu_item(index: usize, previous: u32, next: u32, label: &[u8]) -> Result<bool, Error> {
    replace_system_menu_value(dcpu32_user::ninep::USER_SYSTEM_MENU_ITEMS_PATH, index, previous, next, None, label)
}

fn replace_system_menu_command(
    index: usize, previous: u32, next: u32, expected: Option<dcpu32_win_user::SystemMenuCommand>,
    replacement: dcpu32_win_user::SystemMenuCommand, label: &[u8],
) -> Result<bool, Error> {
    let mut commands = [0; 10];
    commands[..5].copy_from_slice(&encode_system_menu_command(expected));
    commands[5..].copy_from_slice(&encode_system_menu_command(Some(replacement)));
    replace_system_menu_value(
        dcpu32_user::ninep::USER_SYSTEM_MENU_COMMANDS_PATH, index, previous, next, Some(commands), label,
    )
}

fn encode_system_menu_command(command: Option<dcpu32_win_user::SystemMenuCommand>) -> [u8; 5] {
    use dcpu32_win_user::SystemMenuCommand;
    let (tag, id) = match command {
        None => (0, 0),
        Some(SystemMenuCommand::Command(id)) => (1, id),
        Some(SystemMenuCommand::Separator) => (2, 0),
        Some(SystemMenuCommand::SeparatorWithId(id)) => (3, id),
    };
    let [a, b, c, d] = id.to_le_bytes();
    [tag, a, b, c, d]
}

fn remove_system_menu_item(index: usize) -> Result<(), Error> {
    let path = dcpu32_user::ninep::USER_SYSTEM_MENU_ITEMS_PATH;
    let remove = dcpu32_user::ninep::USER_SYSTEM_MENU_REMOVE as usize;
    if replace_system_menu_value(path, index | remove, 0, 0, None, b"")? {
        Ok(())
    } else {
        Err(Error::WindowSession(EAGAIN))
    }
}

fn replace_system_menu_value(
    path: &[u8], index: usize, previous: u32, next: u32, commands: Option<[u8; 10]>, label: &[u8],
) -> Result<bool, Error> {
    let mut request = [0; 22 + dcpu32_win_user::SYSTEM_MENU_LABEL_BYTES];
    let (header, payload) = request.split_at_mut(12);
    let prefix = if let Some(commands) = commands {
        payload[..commands.len()].copy_from_slice(&commands);
        commands.len()
    } else { 0 };
    let destination = &mut payload[prefix..];
    let destination = destination.get_mut(..label.len()).ok_or(Error::InvalidParameter)?;
    destination.copy_from_slice(label);
    let index = u32::try_from(index).map_err(|_| Error::InvalidParameter)?;
    for (field, value) in header.chunks_exact_mut(4).zip([index, previous, next]) {
        field.copy_from_slice(&value.to_le_bytes());
    }
    let request = &request[..12 + prefix + label.len()];
    let fd = open(path, O_WRONLY | O_CLOEXEC)
        .map_err(Error::WindowSession)?;
    let result = match write(fd, request) {
        Ok(count) if count == request.len() => Ok(true),
        Ok(_) => Err(EIO),
        Err(EAGAIN) => Ok(false),
        Err(error) => Err(error),
    };
    let closed = close(fd);
    result.and_then(|changed| closed.map(|()| changed)).map_err(Error::WindowSession)
}

/// Find the first matching top-level window in the graphical session's order.
pub fn find_session_window(user: &mut User, class: Option<&[u8]>, caption: Option<&[u8]>) -> Result<Option<SessionWindow>, Error> {
    find_session_window_by_class(user, class.map(ClassSelector::Name), caption)
}

pub fn find_session_window_by_class(
    user: &mut User,
    selector: Option<ClassSelector<'_>>,
    caption: Option<&[u8]>,
) -> Result<Option<SessionWindow>, Error> {
    let mut integer = [0; INTEGER_ATOM_NAME_BYTES];
    let class = selector.map(|selector| selector.lookup_name(&mut integer)).transpose()?.flatten();
    if class.is_some_and(|key| key.contains(&0)) || caption.is_some_and(|key| key.contains(&0)) {
        return Err(Error::InvalidParameter);
    }
    let class = class.filter(|key| key.len() <= MESSAGE_NAME_MAX);
    let property_atom = class.is_some_and(|key| user.has_property_atom(key));
    if property_atom && class.is_some_and(|key| key.len() > USER_WINDOW_CLASS_BYTES) {
        // A registered class cannot hold an atom name this long.
        return Ok(None);
    }
    user.sync_session_class_names(getpid().map_err(Error::WindowSession)?)?;
    user.sync_session_top_level()?;
    let mut bytes = [0; 3 + MESSAGE_NAME_MAX];
    let class_key = class.unwrap_or_default();
    let class_len = class.map_or(USER_WINDOW_NAME_WILDCARD, |key| {
        if key.len() > USER_WINDOW_CLASS_BYTES { return USER_WINDOW_FIND_LONG_CLASS; }
        let numeric = key.strip_prefix(b"#").is_some_and(|digits| digits.iter().all(u8::is_ascii_digit));
        key.len() as u8 | if numeric || property_atom || user.find_class(key).is_some() { 0 } else { USER_WINDOW_FIND_OEM_CLASS }
    });
    if caption.is_some() {
        bytes[..2].copy_from_slice(&[USER_WINDOW_FIND_CANDIDATES, class_len]);
    } else {
        bytes[..2].copy_from_slice(&[class_len, USER_WINDOW_NAME_WILDCARD]);
    }
    let start = if class_len == USER_WINDOW_FIND_LONG_CLASS {
        bytes[2] = class_key.len() as u8;
        3
    } else { 2 };
    write_window_key(&mut bytes[start..], class_key);
    let request = &bytes[..start + class_key.len()];
    let fd = open(USER_WINDOW_FIND_PATH, O_RDWR | O_CLOEXEC).map_err(Error::WindowSession)?;
    let result = (|| {
        if write(fd, request).map_err(Error::WindowSession)? != request.len() {
            return Err(Error::WindowSession(EIO));
        }
        if let Some(caption) = caption {
            return find_candidate(user, fd, caption);
        }
        let mut reply = [0; USER_WINDOW_FIND_REPLY_BYTES];
        if super::read_reply(fd, &mut reply).map_err(Error::WindowSession)? != reply.len() {
            return Err(Error::WindowSession(EIO));
        }
        decode_session_identity(&reply)
    })();
    let closed = close(fd).map_err(Error::WindowSession);
    result.and_then(|window| closed.map(|()| window))
}

fn decode_session_identity(bytes: &[u8]) -> Result<Option<SessionWindow>, Error> {
    let bytes = bytes.first_chunk::<8>().ok_or(Error::WindowSession(EIO))?;
    let process = u32::from_le_bytes(bytes[..4].try_into().unwrap());
    let id = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    match (process, id) {
        (0, 0) => Ok(None),
        (0, _) | (_, 0) => Err(Error::WindowSession(EIO)),
        _ => Ok(Some(SessionWindow { process, id })),
    }
}

pub(super) fn find_session_window_at(
    user: &mut User,
    point: dcpu32_win_user::Point,
    mut probe: impl FnMut(&mut User, SessionWindow) -> Result<Option<SessionWindow>, Error>,
) -> Result<Option<SessionWindow>, Error> {
    user.sync_session_top_level()?;
    let mut request = [0; 9];
    request[0] = USER_WINDOW_FIND_POINT;
    request[1..5].copy_from_slice(&point.x.to_le_bytes());
    request[5..].copy_from_slice(&point.y.to_le_bytes());
    let fd = open(USER_WINDOW_FIND_PATH, O_RDWR | O_CLOEXEC).map_err(Error::WindowSession)?;
    let result = (|| {
        if write(fd, &request).map_err(Error::WindowSession)? != request.len() {
            return Err(Error::WindowSession(EIO));
        }
        let mut reply = [0; USER_WINDOW_FIND_REPLY_BYTES];
        loop {
            let size = super::read_reply(fd, &mut reply).map_err(Error::WindowSession)?;
            if size == 0 {
                return Ok(None);
            }
            if size != reply.len() {
                return Err(Error::WindowSession(EIO));
            }
            if let Some(window) = decode_session_identity(&reply)? {
                if let Some(match_window) = probe(user, window)? {
                    return Ok(Some(match_window));
                }
            }
        }
    })();
    let closed = close(fd).map_err(Error::WindowSession);
    result.and_then(|window| closed.map(|()| window))
}

fn find_candidate(user: &mut User, fd: i32, caption: &[u8]) -> Result<Option<SessionWindow>, Error> {
    let mut record = [0; USER_WINDOW_CANDIDATE_BYTES];
    loop {
        let length = read(fd, &mut record).map_err(Error::WindowSession)?;
        if length == 0 {
            return Ok(None);
        }
        if length != record.len() {
            return Err(Error::WindowSession(EIO));
        }
        let Some(window) = decode_session_identity(&record)? else { continue };
        let matches = match record[8] {
            USER_WINDOW_NAME_WILDCARD => {
                let mut text = [0; FIND_WINDOW_TEXT_BUFFER_BYTES];
                match super::sent_messages::get_session_window_text(user, window, &mut text) {
                    Ok(length) => user.find_window_caption_matches(&text[..length as usize], caption),
                    Err(Error::InvalidWindow | Error::InvalidParameter) => false,
                    Err(error) => return Err(error),
                }
            }
            length => {
                let text = record.get(9..9 + usize::from(length)).ok_or(Error::WindowSession(EIO))?;
                user.find_window_caption_matches(text, caption)
            }
        };
        if matches {
            return Ok(Some(window));
        }
    }
}

pub(super) fn ordered_session_windows<'a>(
    user: &mut User,
    buffer: &'a mut [u8; USER_TOP_LEVEL_SNAPSHOT_BYTES],
) -> Result<impl Iterator<Item = SessionWindow> + 'a, Error> {
    user.sync_session_top_level()?;
    let records = read_session_window_records(buffer)?;
    Ok(records.iter().map(top_level_identity))
}

fn read_session_window_records(
    buffer: &mut [u8; USER_TOP_LEVEL_SNAPSHOT_BYTES],
) -> Result<&mut [[u8; 16]], Error> {
    let length = crate::io::input(USER_TOP_LEVEL_PATH, |fd| read(fd, buffer))
        .map_err(Error::WindowSession)?;
    let bad_snapshot = Error::WindowSession(EIO);
    let (header, bytes) = buffer.get_mut(..length).and_then(|bytes| bytes.split_first_chunk_mut::<4>())
        .ok_or(bad_snapshot)?;
    let (records, remainder) = bytes.as_chunks_mut::<16>();
    if !remainder.is_empty() || u32::from_le_bytes(*header) as usize != records.len() {
        return Err(bad_snapshot);
    }
    for record in records.iter() {
        let [process, window, group, rank] = top_level_record(record);
        if process == 0 || window == 0 || group > 3 || rank as usize >= USER_TOP_LEVEL_SNAPSHOT_BYTES / 16 {
            return Err(bad_snapshot);
        }
    }
    Ok(records)
}

fn top_level_identity(bytes: &[u8; 16]) -> SessionWindow {
    let [process, id, _, _] = top_level_record(bytes);
    SessionWindow { process, id }
}

fn top_level_record(bytes: &[u8; 16]) -> [u32; 4] {
    let (fields, _) = bytes.as_chunks::<4>();
    core::array::from_fn(|index| u32::from_le_bytes(fields[index]))
}

pub fn post_app_message(process: u32, id: u32, wparam: u32, lparam: i32) -> Result<(), u32> {
    post(SessionMessage { process, window: 0, id, wparam, lparam })
}

pub fn post_window_message(window: SessionWindow, id: u32, wparam: u32, lparam: i32) -> Result<(), u32> {
    if window.id == 0 {
        return Err(EINVAL);
    }
    post(SessionMessage { process: window.process, window: window.id, id, wparam, lparam })
}

/// Post an asynchronous WM_COMMAND notification from a registered child control.
pub fn post_control_command(
    parent: SessionWindow, control: SessionWindow, id: u32, notification: i32,
) -> Result<(), u32> {
    post_control_message(parent, control, USER_CONTROL_COMMAND, id, notification)
}

/// Post a scroll notification from a registered child scrollbar.
pub fn post_control_scroll(
    parent: SessionWindow, control: SessionWindow, orientation: ScrollOrientation,
    request: u32, position: i32,
) -> Result<(), u32> {
    post_control_message(parent, control, orientation.notification_message(), request, position)
}

fn post_control_message(
    parent: SessionWindow, control: SessionWindow, id: u32, wparam: u32, lparam: i32,
) -> Result<(), u32> {
    let message = SessionMessage { process: parent.process, window: parent.id, id, wparam, lparam };
    let source = SessionControlSource { process: control.process, window: control.id };
    let mut bytes = [0; USER_MESSAGE_BYTES + USER_POST_CONTROL_SOURCE_BYTES];
    bytes[..USER_MESSAGE_BYTES].copy_from_slice(&message.to_bytes());
    bytes[USER_MESSAGE_BYTES..].copy_from_slice(&source.to_bytes());
    write_post_record(&bytes)
}

/// Retail USER.110 accepts a local HWND or broadcasts to the top-level snapshot.
pub fn post_window_message_retail(
    user: &mut User, window: WindowHandle, id: u32, wparam: u32, lparam: i32,
) -> Result<(), Error> {
    if window != WindowHandle::BROADCAST {
        return user.post_message(dcpu32_win_user::Message::window(window, id, wparam, lparam));
    }
    let local = getpid().map_err(Error::WindowSession)?;
    let mut snapshot = [0; USER_TOP_LEVEL_SNAPSHOT_BYTES];
    // The retail callback continues even if a particular window's queue is full.
    for target in ordered_session_windows(user, &mut snapshot)? {
        if target.process == local {
            if let Ok(window) = user.session_handle(target) {
                let _ = user.post_message(dcpu32_win_user::Message::window(window, id, wparam, lparam));
            }
        } else {
            let _ = post_window_message(target, id, wparam, lparam);
        }
    }
    Ok(())
}

pub const fn posted_queue_session() -> PostedQueueSession {
    PostedQueueSession { publish: publish_posted_queue, receive: receive_session_messages }
}

fn publish_posted_queue(capacity: u32, local: u32, reserve: bool) -> Result<bool, Error> {
    let flags = capacity | (u32::from(reserve) * USER_POST_QUEUE_RESERVE);
    let mut bytes = [0; USER_POST_QUEUE_BYTES];
    bytes[..4].copy_from_slice(&flags.to_le_bytes());
    bytes[4..].copy_from_slice(&local.to_le_bytes());
    match write_post_record(&bytes) {
        Ok(()) => Ok(true),
        Err(EBUSY) if reserve => Ok(false),
        Err(EAGAIN) => Err(Error::Capacity),
        Err(errno) => Err(Error::WindowSession(errno)),
    }
}

fn post(message: SessionMessage) -> Result<(), u32> {
    write_post_record(&message.to_bytes())
}

fn write_post_record(bytes: &[u8]) -> Result<(), u32> {
    let fd = open(USER_EVENT_PATH, O_WRONLY)?;
    let result = write(fd, bytes).and_then(|count| {
        if count == bytes.len() { Ok(()) } else { Err(EIO) }
    });
    result.and(close(fd))
}

/// Import pending session posts into the application's normal USER queue.
pub fn receive_session_messages(user: &mut User) -> Result<(), Error> {
    SessionMessageSource::open(user)?.receive(user)
}

pub fn yield_edit_input(user: &mut User) -> Result<(), Error> {
    dcpu32_user::process::sched_yield().map_err(Error::WindowSession)?;
    receive_session_messages(user)?;
    SessionKeyboardSource::open_combined(user)?.receive_one(user)
}

const POSTED_CONTROL_COMMAND_BYTES: usize = POSTED_USER_MESSAGE_BYTES + USER_POST_CONTROL_SOURCE_BYTES;

pub struct SessionMessageSource {
    fd: i32,
    process: u32,
}

impl SessionMessageSource {
    pub fn open(user: &mut User) -> Result<Self, Error> {
        let process = user.session_window(WindowHandle::DESKTOP)?.process;
        user.sync_session_posted_queue()?;
        let fd = open(USER_EVENT_PATH, O_RDONLY | O_CLOEXEC).map_err(Error::WindowSession)?;
        Ok(Self { fd, process })
    }

    pub fn fd(&self) -> i32 {
        self.fd
    }

    /// Consume complete records while the application has room to import them.
    pub fn receive(&self, user: &mut User) -> Result<(), Error> {
        self.receive_up_to(user, usize::MAX)
    }

    pub fn receive_one(&self, user: &mut User) -> Result<(), Error> {
        self.receive_up_to(user, 1)
    }

    fn receive_up_to(&self, user: &mut User, limit: usize) -> Result<(), Error> {
        if getpid().map_err(Error::WindowSession)? != self.process {
            return Err(Error::WindowSession(EPERM));
        }
        user.sync_session_posted_queue()?;
        for _ in 0..limit {
            if !user.can_receive_posted_message() {
                break;
            }
            let mut bytes = [0; POSTED_USER_MESSAGE_BYTES + USER_POST_CONTROL_SOURCE_BYTES];
            let length = match read(self.fd, &mut bytes) {
                Ok(count) if matches!(count, POSTED_USER_MESSAGE_BYTES | POSTED_CONTROL_COMMAND_BYTES) => count,
                Err(EAGAIN) => break,
                Err(errno) => return Err(Error::WindowSession(errno)),
                _ => return Err(Error::WindowSession(EIO)),
            };
            let (record, extension) = bytes[..length].split_at(POSTED_USER_MESSAGE_BYTES);
            let PostedSessionMessage { message, stamp } = PostedSessionMessage::from_bytes(record.try_into().unwrap());
            if message.process != self.process {
                return Err(Error::WindowSession(EIO));
            }
            let target = (message.window != 0).then_some(SessionWindow { process: self.process, id: message.window });
            let [x, y] = stamp.position;
            let point = Point::new(x, y);
            let result = if extension.is_empty() {
                user.receive_posted_message_with_pointer(target, message.id, message.wparam, message.lparam, stamp.time_us, point)
            } else {
                let target = target.filter(|_| message.can_have_control_source()).ok_or(Error::WindowSession(EIO))?;
                let source = SessionControlSource::from_bytes(extension.try_into().unwrap());
                let source = SessionWindow { process: source.process, id: source.window };
                let message = Message::application(message.id, message.wparam, message.lparam);
                user.receive_posted_control_message(target, source, message, stamp.time_us, point)
            };
            match result {
                Ok(()) | Err(Error::InvalidWindow) => (),
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

impl Drop for SessionMessageSource {
    fn drop(&mut self) {
        let _ = close(self.fd);
    }
}

pub struct SessionKeyboardSource {
    fd: i32,
    process: u32,
}

impl SessionKeyboardSource {
    pub fn open(user: &mut User) -> Result<Self, Error> {
        Self::open_path(user, USER_KEYBOARD_PATH)
    }

    pub fn open_combined(user: &mut User) -> Result<Self, Error> {
        Self::open_path(user, USER_INPUT_PATH)
    }

    fn open_path(user: &mut User, path: &[u8]) -> Result<Self, Error> {
        let process = user.session_window(WindowHandle::DESKTOP)?.process;
        let fd = open(path, O_RDONLY | O_CLOEXEC).map_err(Error::WindowSession)?;
        Ok(Self { fd, process })
    }

    pub fn fd(&self) -> i32 {
        self.fd
    }

    pub fn receive(&self, user: &mut User) -> Result<(), Error> {
        self.receive_up_to(user, usize::MAX)
    }

    /// Let the window procedure handle a button edge before routing the next sample.
    pub fn receive_one(&self, user: &mut User) -> Result<(), Error> {
        self.receive_up_to(user, 1)
    }

    fn receive_up_to(&self, user: &mut User, limit: usize) -> Result<(), Error> {
        if getpid().map_err(Error::WindowSession)? != self.process {
            return Err(Error::WindowSession(EPERM));
        }
        let mut synchronized_modal = false;
        for _ in 0..limit {
            if !user.can_receive_device_message() {
                break;
            }
            let mut bytes = [0; SESSION_KEY_BYTES];
            match read(self.fd, &mut bytes) {
                Ok(count) if count == bytes.len() => (),
                Err(EAGAIN) => break,
                Err(errno) => return Err(Error::WindowSession(errno)),
                _ => return Err(Error::WindowSession(EIO)),
            }
            let input = SessionInput::from_bytes(bytes).ok_or(Error::WindowSession(EIO))?;
            if input.process() != self.process {
                return Err(Error::WindowSession(EIO));
            }
            if !synchronized_modal {
                let modal = get_session_system_modal()?;
                user.receive_session_system_modal(modal);
                if modal.is_some_and(|window| window.process != self.process) {
                    break;
                }
                synchronized_modal = true;
            }
            let result = match input {
                SessionInput::Key(key) => {
                    let target = SessionWindow { process: key.process, id: key.window };
                    let modifiers = KeyModifiers { shift: key.modifiers & 1 != 0, control: key.modifiers & 2 != 0 };
                    let hardware_context = key.hardware_context().map(|(control_down, alt_down)| {
                        dcpu32_win_user::HardwareKeyContext {
                            control_down, alt_down, previous_key_down: key.previous_key_down(),
                        }
                    });
                    user.receive_session_key_repeat_at(
                        target, key.virtual_key, key.scan, modifiers, key.time_us, key.repeat_count(), hardware_context,
                    )
                }
                SessionInput::Pointer(pointer) => {
                    let capture = SessionWindow { process: pointer.process, id: pointer.capture };
                    if user.get_capture().is_some_and(|window| user.session_handle(capture) != Ok(window)) {
                        user.release_capture();
                    }
                    use dcpu32_win_user::{
                        Point, MK_LBUTTON, MK_MBUTTON, MK_RBUTTON, WM_LBUTTONDOWN, WM_LBUTTONUP,
                        WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP,
                    };
                    let ids = [WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN,
                               WM_RBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP];
                    let buttons = u32::from(pointer.buttons & 1 != 0) * MK_LBUTTON
                        | u32::from(pointer.buttons & 2 != 0) * MK_RBUTTON
                        | u32::from(pointer.buttons & 4 != 0) * MK_MBUTTON;
                    if matches!(pointer.action, 1 | 3 | 5) {
                        user.set_double_click_time(get_session_double_click_time()?);
                    }
                    let id = ids[usize::from(pointer.action)];
                    let point = Point::new(pointer.x.into(), pointer.y.into());
                    if pointer.target == 0 {
                        user.swap_mouse_button(pointer.swapped);
                        user.receive_session_pointer_at(id, point, buttons, pointer.time_us)
                    } else {
                        let target = SessionWindow { process: pointer.process, id: pointer.target };
                        let delivered = user.receive_session_pointer_offer(
                            target, pointer.target_subtree, id, point, buttons, pointer.time_us, pointer.swapped,
                        );
                        let mut reply = [0; 5 + SESSION_KEY_BYTES];
                        reply[0] = dcpu32_user::ninep::USER_POINTER_REPLY;
                        reply[1] = u8::from(matches!(delivered, Ok(false) | Err(Error::InvalidWindow)));
                        reply[5..].copy_from_slice(&bytes);
                        match write_window_identity(&reply) {
                            Ok(()) | Err(Error::WindowSession(ENOENT)) => (),
                            Err(error) => return Err(error),
                        }
                        delivered.map(|_| ())
                    }
                }
            };
            match result {
                Ok(()) | Err(Error::InvalidWindow) => (),
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

impl Drop for SessionKeyboardSource {
    fn drop(&mut self) {
        let _ = close(self.fd);
    }
}

fn update_property_atom(window: SessionWindow, name: &[u8], add: bool) -> Result<(), Error> {
    let mut packet = [0; 6 + MESSAGE_NAME_MAX];
    packet[0] = dcpu32_user::ninep::USER_PROPERTY_ATOM_UPDATE;
    packet[1] = u8::from(add);
    packet[2..6].copy_from_slice(&window.id.to_le_bytes());
    packet[6..6 + name.len()].copy_from_slice(name);
    let bytes = &packet[..6 + name.len()];
    let fd = open(USER_WINDOW_FIND_PATH, O_WRONLY | O_CLOEXEC).map_err(Error::WindowSession)?;
    let result = write(fd, bytes).and_then(|written| if written == bytes.len() { Ok(()) } else { Err(EIO) });
    let _ = close(fd);
    result.map_err(Error::WindowSession)
}

fn publish_classes(names: &[&[u8]]) -> Result<u32, Error> {
    let process = getpid().map_err(Error::WindowSession)?;
    let mut records = [[0; USER_CLASS_RECORD_BYTES]; USER_CLASS_SNAPSHOT_LIMIT];
    for (record, name) in records[..names.len()].iter_mut().zip(names) {
        record[0] = name.len() as u8;
        write_window_key(&mut record[1..], name);
    }
    let bytes = if names.is_empty() {
        &[USER_CLASS_SNAPSHOT_CLEAR][..]
    } else {
        records[..names.len()].as_flattened()
    };
    let fd = open(USER_WINDOW_FIND_PATH, O_WRONLY | O_CLOEXEC).map_err(Error::WindowSession)?;
    let result = write(fd, bytes).and_then(|written| if written == bytes.len() { Ok(()) } else { Err(EIO) });
    result.and(close(fd)).map(|()| process).map_err(Error::WindowSession)
}

fn acquire(previous: Option<SessionWindow>) -> Result<SessionWindow, Error> {
    let process = getpid().map_err(Error::WindowSession)?;
    if let Some(window) = previous.filter(|window| window.process == process) {
        return Ok(window);
    }
    let id = crate::io::input(USER_WINDOW_PATH, |fd| {
        let mut bytes = [0; 4];
        if read(fd, &mut bytes)? != bytes.len() {
            return Err(EIO);
        }
        Ok(u32::from_le_bytes(bytes))
    }).map_err(Error::WindowSession)?;
    Ok(SessionWindow { process, id })
}

fn publish_structural_parent(child: SessionWindow, parent: Option<SessionWindow>) -> Result<(), Error> {
    let mut request = [0; 12];
    request[..4].copy_from_slice(&child.id.to_le_bytes());
    if let Some(parent) = parent {
        request[4..8].copy_from_slice(&parent.process.to_le_bytes());
        request[8..].copy_from_slice(&parent.id.to_le_bytes());
    }
    write_window_identity(&request)
}

fn publish_popup_owner(popup: SessionWindow, owner: Option<SessionWindow>) -> Result<(), Error> {
    let mut request = [0; 13];
    request[0] = dcpu32_user::ninep::USER_POPUP_OWNER_UPDATE;
    request[1..5].copy_from_slice(&popup.id.to_le_bytes());
    if let Some(owner) = owner {
        request[5..9].copy_from_slice(&owner.process.to_le_bytes());
        request[9..].copy_from_slice(&owner.id.to_le_bytes());
    }
    write_window_identity(&request)
}

fn publish_window_relation(
    window: SessionWindow, related: Option<SessionWindow>, structural: bool,
) -> Result<(), Error> {
    let mut request = [0; 17];
    request[0] = dcpu32_user::ninep::USER_WINDOW_RELATION_UPDATE;
    let related = related.unwrap_or(SessionWindow { process: 0, id: 0 });
    for (field, value) in request[1..].chunks_exact_mut(4)
        .zip([window.id, related.process, related.id, u32::from(structural)])
    {
        field.copy_from_slice(&value.to_le_bytes());
    }
    write_window_identity(&request)
}

fn notify_popup_owner_visibility(owner: SessionWindow, show: bool) -> Result<(), Error> {
    let mut request = [0; 9];
    request[0] = dcpu32_user::ninep::USER_POPUP_OWNER_VISIBILITY;
    request[1..5].copy_from_slice(&owner.id.to_le_bytes());
    request[5..].copy_from_slice(&u32::from(show).to_le_bytes());
    write_window_identity(&request)
}

fn publish_client_bounds(records: &[(SessionWindow, Rect)]) -> Result<(), Error> {
    write_window_bounds(dcpu32_user::ninep::USER_CLIENT_BOUNDS_UPDATE, records)
}

fn publish_child_pointer_bounds(records: &[(SessionWindow, Rect)]) -> Result<(), Error> {
    write_window_bounds(dcpu32_user::ninep::USER_CHILD_POINTER_BOUNDS_UPDATE, records)
}

fn write_window_bounds(kind: u8, records: &[(SessionWindow, Rect)]) -> Result<(), Error> {
    use dcpu32_user::ninep::USER_CLIENT_BOUNDS_RECORD_BYTES;

    let mut packet = [0; 1 + dcpu32_win_user::MAX_WINDOWS * USER_CLIENT_BOUNDS_RECORD_BYTES];
    packet[0] = kind;
    let data = &mut packet[1..1 + records.len() * USER_CLIENT_BOUNDS_RECORD_BYTES];
    for (record, &(window, bounds)) in data.chunks_exact_mut(USER_CLIENT_BOUNDS_RECORD_BYTES).zip(records) {
        let words = [window.id, bounds.left as u32, bounds.top as u32, bounds.right as u32, bounds.bottom as u32];
        for (field, word) in record.chunks_exact_mut(4).zip(words) {
            field.copy_from_slice(&word.to_le_bytes());
        }
    }
    write_window_identity(&packet[..1 + records.len() * USER_CLIENT_BOUNDS_RECORD_BYTES])
}

fn update_focus(window: SessionWindow, focused: bool) -> Result<Option<SessionWindow>, Error> {
    let [a, b, c, d] = window.id.to_le_bytes();
    exchange_input_owner(USER_FOCUS_PATH, window, focused, &[a, b, c, d, u8::from(focused)])
}

fn update_capture(window: SessionWindow, captured: bool) -> Result<Option<SessionWindow>, Error> {
    if captured {
        return exchange_input_owner(USER_CAPTURE_PATH, window, true, &window.id.to_le_bytes());
    }
    if getpid().map_err(Error::WindowSession)? != window.process {
        return Ok(None);
    }
    let [a, b, c, d] = window.id.to_le_bytes();
    let request = [a, b, c, d, 2];
    let fd = open(USER_CAPTURE_PATH, O_WRONLY | O_CLOEXEC).map_err(Error::WindowSession)?;
    let result = write(fd, &request);
    let closed = close(fd);
    match result.and_then(|count| closed.map(|()| count)).map_err(Error::WindowSession)? {
        0 => Ok(None),
        count if count == request.len() => Ok(Some(window)),
        _ => Err(Error::WindowSession(EIO)),
    }
}

fn update_system_modal(window: SessionWindow, update: SystemModalUpdate) -> Result<Option<SessionWindow>, Error> {
    let command = match update {
        SystemModalUpdate::Clear => 0,
        SystemModalUpdate::Set => 1,
        SystemModalUpdate::Activate => 2,
        SystemModalUpdate::EnterDialog => 3,
        SystemModalUpdate::LeaveDialog => 4,
    };
    let [a, b, c, d] = window.id.to_le_bytes();
    match exchange_input_owner(USER_SYSTEM_MODAL_PATH, window, command != 0, &[a, b, c, d, command]) {
        Err(Error::WindowSession(ENOENT | EPERM)) if command == 4 => get_session_system_modal(),
        result => result,
    }
}

/// Set or clear the session's system-modal window and return the previous identity.
pub fn set_session_system_modal(
    user: &mut User,
    target: Option<SessionWindow>,
) -> Result<Option<SessionWindow>, Error> {
    let caller = user.session_window(WindowHandle::DESKTOP)?;
    let mut request = [0; USER_SYSTEM_MODAL_REPLACE_BYTES];
    if let Some(window) = target {
        if window.id == 0 || window.process == 0 {
            return Err(Error::InvalidWindow);
        }
        request[..4].copy_from_slice(&window.process.to_le_bytes());
        request[4..].copy_from_slice(&window.id.to_le_bytes());
    }
    let previous = exchange_input_owner(USER_SYSTEM_MODAL_PATH, caller, true, &request)?;
    user.receive_session_system_modal(target);
    Ok(previous)
}

/// Transfer the current system-modal window to a published session window.
pub fn transfer_session_system_modal(
    user: &mut User,
    source: WindowHandle,
    target: SessionWindow,
) -> Result<Option<SessionWindow>, Error> {
    let source = user.session_window(source)?;
    if target.process == 0 || target.id == 0 {
        return Err(Error::InvalidWindow);
    }
    let previous = exchange_system_modal(source, Some(target))?;
    user.receive_session_system_modal(Some(target));
    Ok(previous)
}

fn exchange_system_modal(
    source: SessionWindow, target: Option<SessionWindow>,
) -> Result<Option<SessionWindow>, Error> {
    let (process, id) = target.map_or((0, 0), |target| (target.process, target.id));
    let mut request = [0; USER_SYSTEM_MODAL_TRANSFER_BYTES];
    for (field, value) in request.chunks_exact_mut(4).zip([source.id, process, id]) {
        field.copy_from_slice(&value.to_le_bytes());
    }
    exchange_input_owner(USER_SYSTEM_MODAL_PATH, source, true, &request)
}

fn exchange_input_owner(
    path: &[u8],
    window: SessionWindow,
    active: bool,
    request: &[u8],
) -> Result<Option<SessionWindow>, Error> {
    if getpid().map_err(Error::WindowSession)? != window.process {
        return if active { Err(Error::WindowSession(EPERM)) } else { Ok(None) };
    }
    let fd = open(path, O_RDWR | O_CLOEXEC).map_err(Error::WindowSession)?;
    let result = (|| {
        if write(fd, request)? != request.len() {
            return Err(EIO);
        }
        let mut reply = [0; 8];
        if super::read_reply(fd, &mut reply)? != reply.len() {
            return Err(EIO);
        }
        Ok(reply)
    })();
    let closed = close(fd);
    let reply = result.and_then(|reply| closed.map(|()| reply)).map_err(Error::WindowSession)?;
    decode_session_identity(&reply)
}

/// Load the shared OEM timer epoch and a fresh sample through POSIX and 9P.
pub fn synchronize_session_timer(user: &mut User) -> Result<(), Error> {
    let (origin_us, now_us) = crate::io::input(USER_TIMER_CLOCK_PATH, |fd| {
        let mut bytes = [0; USER_TIMER_CLOCK_BYTES];
        if super::read_reply(fd, &mut bytes)? != bytes.len() {
            return Err(EIO);
        }
        Ok((
            u64::from_le_bytes(bytes[..8].try_into().unwrap()),
            u64::from_le_bytes(bytes[8..].try_into().unwrap()),
        ))
    }).map_err(Error::WindowSession)?;
    user.receive_session_timer_clock(origin_us, now_us)
}

fn update_caret(window: SessionWindow, update: CaretSessionUpdate) -> Result<bool, Error> {
    let (kind, position) = match update {
        CaretSessionUpdate::Claim { expected_position } => (1, Some(expected_position)),
        CaretSessionUpdate::Move { position } => (2, Some(position)),
        CaretSessionUpdate::Release => (0, None),
    };
    if getpid().map_err(Error::WindowSession)? != window.process {
        return if position.is_none() { Ok(true) } else { Err(Error::WindowSession(EPERM)) };
    }
    let mut request = [0; 13];
    request[..4].copy_from_slice(&window.id.to_le_bytes());
    request[4] = kind;
    let request = if let Some(position) = position {
        request[5..9].copy_from_slice(&position.x.to_le_bytes());
        request[9..].copy_from_slice(&position.y.to_le_bytes());
        &request[..]
    } else {
        &request[..5]
    };
    let fd = open(USER_CARET_PATH, O_WRONLY | O_CLOEXEC).map_err(Error::WindowSession)?;
    let result = match write(fd, request) {
        Ok(written) if written == request.len() => Ok(true),
        Ok(_) => Err(EIO),
        Err(EAGAIN) if kind == 1 => Ok(false),
        Err(error) => Err(error),
    };
    let closed = close(fd);
    result.and_then(|committed| closed.map(|()| committed)).map_err(Error::WindowSession)
}

/// Read the saved session coordinates, including when there is no caret owner.
pub fn get_session_caret_pos() -> Result<Point, Error> {
    crate::io::input(USER_CARET_PATH, |fd| {
        let mut reply = [0; 8];
        if super::read_reply(fd, &mut reply)? != reply.len() {
            return Err(EIO);
        }
        let x = i32::from_le_bytes(reply[..4].try_into().unwrap());
        let y = i32::from_le_bytes(reply[4..].try_into().unwrap());
        Ok(Point::new(x, y))
    }).map_err(Error::WindowSession)
}

/// Return the current keyboard focus in the graphical session.
pub fn get_session_focus() -> Result<Option<SessionWindow>, Error> {
    read_input_owner(USER_FOCUS_PATH)
}

/// Return the current system-modal window in the graphical session.
pub fn get_session_system_modal() -> Result<Option<SessionWindow>, Error> {
    read_input_owner(USER_SYSTEM_MODAL_PATH)
}

/// Return the current mouse capture in the graphical session.
pub fn get_session_capture() -> Result<Option<SessionWindow>, Error> {
    read_input_owner(USER_CAPTURE_PATH)
}

/// Read the interval that applies to new click sequences in this session.
pub fn get_session_double_click_time() -> Result<u32, Error> {
    crate::io::input(USER_DOUBLE_CLICK_PATH, |fd| {
        let mut reply = [0; 4];
        if super::read_reply(fd, &mut reply)? != reply.len() {
            return Err(EIO);
        }
        Ok(u32::from_le_bytes(reply))
    }).map_err(Error::WindowSession)
}

/// Set the interval for the graphical session. Zero restores the default.
pub fn set_session_double_click_time(millis: u32) -> Result<(), Error> {
    write_session_interval(USER_DOUBLE_CLICK_PATH, millis)
}

/// Read the session's current SM_SWAPBUTTON value.
pub fn get_session_mouse_button_swap() -> Result<i32, Error> {
    crate::io::input(USER_MOUSE_SWAP_PATH, |fd| {
        let mut reply = [0; 4];
        if super::read_reply(fd, &mut reply)? != reply.len() {
            return Err(EIO);
        }
        Ok(i32::from_le_bytes(reply))
    }).map_err(Error::WindowSession)
}

/// Read the session's last hardware Ctrl and Alt scan bytes, in that order.
pub fn get_session_modifier_scans() -> Result<[u8; 2], Error> {
    crate::io::input(dcpu32_user::ninep::USER_KEYBOARD_STATE_PATH, |fd| {
        let mut snapshot = [0; 3];
        if super::read_reply(fd, &mut snapshot)? != snapshot.len() {
            return Err(EIO);
        }
        Ok([snapshot[1], snapshot[2]])
    }).map_err(Error::WindowSession)
}

/// Swap the session's logical buttons and return the setting replaced by this call.
pub fn swap_session_mouse_button(user: &mut User, setting: i32) -> Result<i32, Error> {
    loop {
        let previous = get_session_mouse_button_swap()?;
        if previous != setting {
            let mut request = [0; 8];
            request[..4].copy_from_slice(&previous.to_le_bytes());
            request[4..].copy_from_slice(&setting.to_le_bytes());
            let fd = open(USER_MOUSE_SWAP_PATH, O_WRONLY | O_CLOEXEC).map_err(Error::WindowSession)?;
            let result = write(fd, &request);
            let closed = close(fd);
            match result.and_then(|count| closed.map(|()| count)).map_err(Error::WindowSession)? {
                0 => continue,
                8 => (),
                _ => return Err(Error::WindowSession(EIO)),
            }
        }
        user.swap_mouse_button(setting != 0);
        return Ok(previous);
    }
}

pub fn set_session_caret_blink_time(millis: u32) -> Result<(), Error> {
    write_session_interval(USER_CARET_BLINK_PATH, millis)
}

/// USER.168 publishes the setting and rearms a caret owned by the caller.
pub fn set_session_caret_blink_time_oem(user: &mut User, millis: u32) -> Result<(), Error> {
    set_session_caret_blink_time(millis)?;
    SessionCaretBlinkSource::open()?.synchronize(user)?;
    user.advance_monotonic_time(dcpu32_user::time::monotonic_micros().map_err(Error::WindowSession)?)
}

pub fn get_session_caret_blink_time() -> Result<u32, Error> {
    SessionCaretBlinkSource::open()?.snapshot().map(|([_, interval, _], _)| interval)
}

fn write_session_interval(path: &[u8], millis: u32) -> Result<(), Error> {
    let fd = open(path, O_WRONLY | O_CLOEXEC).map_err(Error::WindowSession)?;
    let result = write(fd, &millis.to_le_bytes()).and_then(|written| if written == 4 { Ok(()) } else { Err(EIO) });
    result.and(close(fd)).map_err(Error::WindowSession)
}

/// One observation of the session caret setting. Open a new source before
/// sleeping to arm POLLIN for changes that follow the initial snapshot.
pub struct SessionCaretBlinkSource(i32);

impl SessionCaretBlinkSource {
    pub fn open() -> Result<Self, Error> {
        open(USER_CARET_BLINK_PATH, O_RDONLY | O_CLOEXEC).map(Self).map_err(Error::WindowSession)
    }

    pub fn fd(&self) -> i32 {
        self.0
    }

    fn snapshot(&self) -> Result<([u32; 3], Option<SessionWindow>), Error> {
        let mut bytes = [0; USER_CARET_BLINK_BYTES];
        if super::read_reply(self.0, &mut bytes).map_err(Error::WindowSession)? != bytes.len() {
            return Err(Error::WindowSession(EIO));
        }
        let timing = core::array::from_fn(|i| u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap()));
        Ok((timing, decode_session_identity(&bytes[12..])?))
    }

    pub fn synchronize(&self, user: &mut User) -> Result<(), Error> {
        let ([revision, interval, changed_at], owner) = self.snapshot()?;
        user.receive_session_caret_owner(owner);
        user.receive_session_caret_blink_time(revision, interval, changed_at)
    }
}

impl Drop for SessionCaretBlinkSource {
    fn drop(&mut self) {
        let _ = close(self.0);
    }
}

fn read_input_owner(path: &[u8]) -> Result<Option<SessionWindow>, Error> {
    let reply = crate::io::input(path, |fd| {
        let mut reply = [0; 8];
        if super::read_reply(fd, &mut reply)? != reply.len() {
            return Err(EIO);
        }
        Ok(reply)
    }).map_err(Error::WindowSession)?;
    decode_session_identity(&reply)
}

fn publish_top_level(windows: &[SessionTopLevelWindow]) -> Result<(), Error> {
    const RECORD_BYTES: usize = USER_TOP_LEVEL_TEXT_RECORD_BYTES + USER_TOP_LEVEL_BOUNDS_BYTES + 8;
    let mut bytes = [0; 4 + MAX_WINDOWS * RECORD_BYTES];
    let size = 4 + windows.len() * RECORD_BYTES;
    let (header, records) = bytes.get_mut(..size).ok_or(Error::Capacity)?.split_at_mut(4);
    header.copy_from_slice(&(windows.len() as u32 | USER_TOP_LEVEL_NAMED | USER_TOP_LEVEL_TEXT | USER_TOP_LEVEL_BOUNDS | USER_TOP_LEVEL_TILE_ORIGINS).to_le_bytes());
    for (window, record) in windows.iter().zip(records.chunks_exact_mut(RECORD_BYTES)) {
        let (record, bounds) = record.split_at_mut(USER_TOP_LEVEL_TEXT_RECORD_BYTES);
        record[..4].copy_from_slice(&window.id.to_le_bytes());
        let (bounds, origin) = bounds.split_at_mut(USER_TOP_LEVEL_BOUNDS_BYTES);
        let mut flags = if window.raise { USER_TOP_LEVEL_RAISE } else { 0 };
        if let Some(point) = window.tile_origin {
            flags |= USER_TOP_LEVEL_TILE;
            origin[..4].copy_from_slice(&point.x.to_le_bytes());
            origin[4..].copy_from_slice(&point.y.to_le_bytes());
        }
        record[4..8].copy_from_slice(&(window.group as u32 | flags).to_le_bytes());
        record[8] = window.class().len() as u8;
        record[9] = window.caption().len() as u8
            | if window.custom_text { USER_TOP_LEVEL_CUSTOM_TEXT } else { 0 };
        let (keys, raw) = record[10..].split_at_mut(USER_WINDOW_CLASS_BYTES + USER_WINDOW_CAPTION_BYTES);
        let (class_data, caption_data) = keys.split_at_mut(USER_WINDOW_CLASS_BYTES);
        write_window_key(class_data, window.class());
        write_window_key(caption_data, window.caption());
        raw[..window.caption().len()].copy_from_slice(window.caption());
        if let Some(rect) = window.pointer_bounds {
            for (field, edge) in bounds.chunks_exact_mut(4).zip([rect.left, rect.top, rect.right, rect.bottom]) {
                field.copy_from_slice(&edge.to_le_bytes());
            }
        }
    }
    let fd = open(USER_TOP_LEVEL_PATH, O_WRONLY | O_CLOEXEC).map_err(Error::WindowSession)?;
    let result = write(fd, &bytes[..size]).and_then(|count| {
        if count == size { Ok(()) } else { Err(EIO) }
    });
    result.and(close(fd)).map_err(Error::WindowSession)
}

fn write_window_key(output: &mut [u8], text: &[u8]) {
    for (byte, &key) in output.iter_mut().zip(text) {
        *byte = fold_window_caption_byte(key);
    }
}

fn release(release: Option<WindowRelease<'_>>, window: SessionWindow) -> Result<(), Error> {
    if getpid().map_err(Error::WindowSession)? != window.process {
        if let Some(release) = release {
            release.commit();
        }
        return Ok(());
    }
    if let Some(release) = release {
        return super::sent_messages::release_window_session(release, window.id);
    }
    write_window_identity(&window.id.to_le_bytes())
}

pub(crate) fn write_window_identity(bytes: &[u8]) -> Result<(), Error> {
    let fd = open(USER_WINDOW_PATH, O_WRONLY).map_err(Error::WindowSession)?;
    let result = write(fd, bytes).and_then(|count| {
        if count == bytes.len() { Ok(()) } else { Err(EIO) }
    });
    result.and(close(fd)).map_err(Error::WindowSession)
}

fn prepare_release(user: &mut User, handle: WindowHandle, window: SessionWindow) -> Result<(), Error> {
    if getpid().map_err(Error::WindowSession)? != window.process {
        return Ok(());
    }
    match super::clipboard::get_clipboard_owner() {
        Ok(Some(owner)) if (owner.process, owner.window) == (window.process, window.id) => {
            user.send_message(handle, WM_RENDERALLFORMATS, 0, 0).map(|_| ())
        }
        Ok(_) | Err(ENOENT) => Ok(()),
        Err(errno) => Err(Error::WindowSession(errno)),
    }
}
