//! Bind native PMWIN calls to the presentation thread implementation.

use dcpu32_user::{
    close, getpid, ninep::pm_queue as wire, open, poll::{poll, PollFd, POLLIN},
    pthread::thread_self, read, write, EAGAIN, EINTR, EIO, O_CLOEXEC, O_RDWR, O_WRONLY,
};
use dcpu32_gpi::{
    bitmap::{delete_bitmap, Bitmap, BitmapInfo, BitmapResource, LoadBitmap},
    device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, GPIF_LONG, OD_MEMORY, PU_PELS},
    pmgre::{BitmapScans, ClipRegionEdit, CreateBitmap},
    region::RegionHandle, Gpi, MixMode, Rect,
};
use dcpu32_win_user::pmwin::{EngineFontAttributes, EngineString, EngineTextOperation, Message, MessageHookKind, PostStamp, QueueApi, QueueLease, RectL,
    SendHookMessage, Thread, PM_MODEL_2X, PM_NOREMOVE, PM_REMOVE, WM_QUIT};
use dcpu32_win_user::pmwin::{HeapOptions, NativeHeap};
use dcpu32_win_user::pmwin::{KeyboardLayout, KeyboardScanTable, ScanTableKind};
use dcpu32_win_user::pmwin::{DBM_HALFTONE, DBM_IMAGEATTRS, DBM_INVERT, DBM_STRETCH, DESKTOP_WINDOW, HWND_DESKTOP};
use dcpu32_win_user::pmwin::{DB_AREAATTRS, DB_AREAMIXMODE, DB_DESTINVERT, DB_DLGBORDER, DB_INTERIOR,
    DB_PATCOPY, DB_PATINVERT, DB_ROP, DB_STANDARD};
use dcpu32_win_user::Point;

mod atoms;
mod draw_text;
mod hooks;
mod clipboard;
mod code_page;
mod queue_proc;
mod thread_registers;
pub(crate) mod window;

pub(super) static QUEUE_API: QueueApi = QueueApi {
    initialize, terminate, create, destroy, post, peek, query_pos, query_time, get, wait, post_window,
    query_desktop_window: window::query_desktop_window,
    query_sys_value: window::query_sys_value,
    set_sys_value: window::set_sys_value,
    query_sys_color: window::query_sys_color,
    set_sys_colors: window::set_sys_colors,
    set_capture: window::set_capture,
    query_capture: window::query_capture,
    set_sys_modal: window::set_sys_modal,
    query_sys_modal: window::query_sys_modal,
    alarm: window::alarm,
    get_phys_key_state: window::get_phys_key_state,
    get_key_state: window::get_key_state,
    set_keyboard_state_table: window::set_keyboard_state_table,
    query_object_window: window::query_object_window,
    register_class: window::register_class,
    create_window: window::create_window,
    destroy_window: window::destroy_window,
    register_window_destroy: window::register_window_destroy,
    query_window_text_length: window::query_window_text_length,
    subclass_window: window::subclass_window,
    set_window_text: window::set_window_text,
    query_window_text: window::query_window_text,
    broadcast_message,
    dispatch_message: window::dispatch_message,
    query_window_pos: window::query_window_pos,
    query_class_info: window::query_class_info,
    send_window,
    start_timer,
    stop_timer,
    set_window_pos: window::set_window_pos,
    show_window: window::show_window,
    is_window_visible: window::is_window_visible,
    query_window_rect: window::query_window_rect,
    invalidate_rect: window::invalidate_rect_with_paint,
    invalidate_region: window::invalidate_region,
    scroll_window: window::scroll_window,
    validate_rect: window::validate_rect,
    validate_region: window::validate_region,
    query_update_rect: window::query_update_rect,
    query_update_region: window::query_update_region,
    exclude_update_region: window::exclude_update_region,
    lock_window_update: window::lock_window_update,
    lock_vis_regions: window::lock_vis_regions,
    update_window: window::update_window,
    begin_paint: window::begin_paint,
    end_paint: window::end_paint,
    is_window: window::is_window,
    is_child: window::is_child,
    window_from_point: window::window_from_point,
    map_window_points: window::map_window_points,
    lock_window: window::lock_window,
    query_window_lock_count: window::query_window_lock_count,
    query_window: window::query_window,
    window_from_id: window::window_from_id,
    begin_enum_windows: window::begin_enum_windows,
    get_next_window: window::get_next_window,
    end_enum_windows: window::end_enum_windows,
    mult_window_from_ids: window::mult_window_from_ids,
    set_window_ushort: window::set_window_ushort,
    query_window_ushort: window::query_window_ushort,
    set_window_ulong: window::set_window_ulong,
    query_window_ulong: window::query_window_ulong,
    set_window_bits: window::set_window_bits,
    query_class_name: window::query_class_name,
    query_window_process: window::query_window_process,
    set_owner: window::set_owner,
    is_window_enabled: window::is_window_enabled,
    enable_window: window::enable_window,
    enable_window_update: window::enable_window_update,
    query_focus: window::query_focus,
    set_focus: window::set_focus,
    set_pointer_pos: window::set_pointer_pos,
    query_pointer_pos: window::query_pointer_pos,
    get_current_time,
    in_send_message,
    query_queue_status: window::query_queue_status,
    fill_rect, invert_rect,
    create_atom_table: atoms::create,
    destroy_atom_table: atoms::destroy,
    add_atom: atoms::add,
    find_atom: atoms::find,
    delete_atom: atoms::delete,
    query_atom_usage: atoms::usage,
    query_atom_length: atoms::length,
    query_atom_name: atoms::name,
    query_system_atom_table: atoms::system,
    open_clipboard: clipboard::open_clipboard,
    close_clipboard: clipboard::close_clipboard,
    enum_clipboard_formats: clipboard::enum_formats,
    query_clipboard_format_info: clipboard::query_format_info,
    set_clipboard_owner: window::set_clipboard_owner,
    query_clipboard_owner: window::query_clipboard_owner,
    set_clipboard_data: clipboard::set_data,
    query_clipboard_data: clipboard::query_data,
    empty_clipboard: clipboard::empty_clipboard,
    set_clipboard_viewer: clipboard::set_viewer,
    enum_dialog_item: window::enum_dialog_item,
    query_window_proc: window::query_window_proc,
    query_queue_info: window::query_queue_info,
    set_mult_window_pos: window::set_mult_window_pos,
    set_parent: window::set_parent,
    query_clipboard_viewer: window::query_clipboard_viewer,
    open_window_dc: window::open_window_dc,
    query_window_dc: window::query_window_dc,
    window_from_dc: window::window_from_dc,
    get_ps: window::get_ps,
    release_ps: window::release_ps,
    get_clip_ps: window::get_clip_ps,
    get_screen_ps: window::get_screen_ps,
    create_cursor: window::create_cursor,
    destroy_cursor: window::destroy_cursor,
    show_cursor: window::show_cursor,
    query_cursor: window::query_cursor,
    calc_frame_rect: window::calc_frame_rect,
    format_frame: window::format_frame,
    create_std_window: window::create_std_window,
    create_frame_controls: window::create_frame_controls,
    set_active_window: window::set_active_window,
    query_active_window: window::query_active_window,
    is_thread_active: window::is_thread_active,
    flash_window: window::flash_window,
    get_max_position: window::get_max_position,
    get_min_position: window::get_min_position,
    def_window_proc: window::def_window_proc,
    frame_window_proc: window::frame_window_proc,
    focus_change: window::focus_change,
    create_pointer: window::pointer::create,
    destroy_pointer: window::pointer::destroy,
    draw_pointer: window::pointer::draw,
    load_pointer: window::pointer::load,
    query_pointer_info: window::pointer::query_info,
    query_sys_pointer: window::pointer::query_system,
    show_pointer: window::show_pointer,
    set_pointer: window::pointer::set_desktop,
    query_pointer: window::pointer::query_desktop,
    load_accel_table: window::accelerator::load,
    create_accel_table: window::accelerator::create,
    destroy_accel_table: window::accelerator::destroy,
    copy_accel_table: window::accelerator::copy,
    translate_accel: window::accelerator::translate,
    set_accel_table: window::accelerator::set_table,
    query_accel_table: window::accelerator::query_table,
    load_string: window::text_resource::load_string,
    load_message: window::text_resource::load_message,
    substitute_strings: window::text_resource::substitute_strings,
    set_last_error,
    get_last_error,
    get_error_info,
    free_error_info,
    create_dialog: window::dialog::create,
    load_dialog: window::dialog::load,
    process_dialog: window::dialog::process,
    dialog_box: window::dialog::dialog_box,
    dismiss_dialog: window::dialog::dismiss,
    def_dialog: window::dialog::def_proc,
    load_menu: window::menu::load,
    create_menu: window::menu::create,
    draw_bitmap,
    load_bitmap,
    get_sys_bitmap,
    draw_border,
    draw_text: draw_text::draw_text,
    track_rect: window::track::track_rect,
    show_track_rect: window::track::show_track_rect,
    set_hook: hooks::set_hook,
    release_hook: hooks::release_hook,
    call_msg_filter: hooks::call_msg_filter,
    message_box: window::message_box::show,
    call_help_hook: window::help::call_registered,
    button_proc: window::button::procedure,
    static_proc: window::static_control::procedure,
    edit_proc: window::entry_field::procedure,
    scrollbar_proc: window::scrollbar::procedure,
    titlebar_proc: window::titlebar::procedure,
    size_border_proc: window::size_border::procedure,
    desktop_proc: window::desktop::procedure,
    message_box_proc: window::message_box::box_proc,
    menu_proc: window::menu::procedure,
    list_box_proc: window::list_box::procedure,
    icon_text_proc: window::icon_text::procedure,
    query_process_cp: code_page::query_process,
    set_cp: window::set_cp,
    query_cp: window::query_cp,
    query_cp_list: code_page::query_list,
    cp_translate_string: code_page::translate_string,
    cp_translate_char: code_page::translate_char,
    compare_strings: code_page::compare_strings,
    upper: code_page::upper,
    upper_char: code_page::upper_char,
    next_char: code_page::next_char,
    prev_char: code_page::prev_char,
    enable_phys_input: window::enable_phys_input,
    is_phys_input_enabled: window::is_phys_input_enabled,
    set_msg_interest: hooks::set_msg_interest,
    system_shutdown,
    cancel_shutdown,
    queue_window_proc: queue_proc::window_proc,
    send_queue_message: queue_proc::send,
    set_queue_proc: queue_proc::set,
    def_queue_proc: queue_proc::default_proc,
    engine_region: crate::gpi_files::region_operation,
    engine_clip_edit,
    engine_clip_query,
    engine_clip_select,
    engine_text,
    engine_bitmap_create,
    engine_bitmap_delete,
    engine_bitmap_select: crate::gpi_files::set_bitmap,
    engine_bitmap_scans,
    engine_bitmap_parameters,
    engine_blt: crate::gpi_files::bit_blt,
    engine_visible_region,
    engine_create_dc,
    engine_delete_dc,
    engine_set_origin,
    engine_query_origin,
    engine_fill_color,
    engine_fill_pattern,
    engine_set_pointer: window::pointer::set_engine,
    engine_take_bounds,
    create_heap,
    destroy_heap,
    available_heap_memory,
    allocate_heap_memory,
    resize_heap_memory,
    free_heap_memory,
    lock_heap,
    msg_semaphore_wait,
    translate_keyboard_message,
    load_character_table,
    load_scan_table,
    set_scan_table,
    query_scan_table,
    scan_id_from_virtual_key,
    fsr_semaphore_enter: crate::pmwin_semaphore::enter,
    fsr_semaphore_leave: crate::pmwin_semaphore::leave,
    fsr_semaphore_exit: crate::pmwin_semaphore::exit,
    fsr_semaphore_check: crate::pmwin_semaphore::check,
    allocate_thread_registers: thread_registers::allocate,
    get_thread_register: thread_registers::get,
    set_thread_register: thread_registers::set,
    save_window_pos: window::save_window_pos,
    initialize_system,
    switch_screen,
    query_hung_process,
    lock_start_input,
    retain_module_handle,
    sync_start_program,
    debug_break,
    engine_process_control,
};

extern "C" fn engine_clip_query<'a>(ps: &Gpi<'a>) -> Option<&'a RegionHandle> {
    ps.clip_region_handle()
}

extern "C" fn engine_clip_edit<'a>(ps: &mut Gpi<'a>, request: &ClipRegionEdit<'a>) -> i32 {
    ps.edit_device_clip_region(request.edit, request.storage).map_or(0, |kind| kind as i32)
}

extern "C" fn engine_clip_select<'a>(ps: &mut Gpi<'a>, next: Option<&'a RegionHandle>) -> i32 {
    ps.select_owned_clip_region(next).map_or(0, |kind| kind as i32)
}

extern "C" fn engine_text(ps: &mut Gpi<'_>, operation: &mut EngineTextOperation<'_>) -> i32 {
    use dcpu32_gpi::pmgre;
    let read = |bytes: &[u8], offset| i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
    match operation {
        EngineTextOperation::Draw(at, bytes) => ps.draw_status(|ps| {
            crate::gpi_window_dc::select_system_font(ps)?;
            ps.set_position(*at)?;
            ps.char_string(None, bytes)
        }).unwrap_or(0),
        EngineTextOperation::SetColors(foreground, background) => {
            let _ = pmgre::gre_entry6(ps, 1, *foreground, 0, 0, pmgre::SET_ATTRIBUTE);
            pmgre::gre_entry6(ps, 2, *background, 0, 0, pmgre::SET_ATTRIBUTE).unwrap_or(0)
        }
        EngineTextOperation::GetColors(out) => {
            let mut bundle = [0; 8];
            if pmgre::gre_entry6_query(ps, 2, 3, &mut bundle, 0, pmgre::QUERY_ATTRS).is_err() { return 0; }
            let (foreground, background) = (read(&bundle, 0), read(&bundle, 4));
            **out = [if foreground == -3 { 7 } else { foreground }, if background == -3 { 0 } else { background }];
            1
        }
        EngineTextOperation::Extent(bytes, out) => {
            if bytes.is_empty() {
                **out = dcpu32_gpi::Point::default();
                return 1;
            }
            let mut box_points = [dcpu32_gpi::Point::default(); 5];
            if crate::gpi_window_dc::select_system_font(ps).is_err()
                || ps.query_text_box(None, bytes, &mut box_points).is_err()
            {
                return 0;
            }
            let Some(width) = box_points[2].x.checked_sub(box_points[0].x) else { return 0; };
            let Some(height) = box_points[0].y.checked_sub(box_points[1].y) else { return 0; };
            **out = dcpu32_gpi::Point::new(width, height);
            1
        }
        EngineTextOperation::FontAttributes(out) => {
            let mut metrics = [0; 116];
            if crate::gpi_window_dc::select_system_font(ps).is_err()
                || ps.current_font_metrics(&mut metrics).is_err()
            {
                return 0;
            }
            **out = EngineFontAttributes {
                average_width: read(&metrics, 100),
                maximum_increment: read(&metrics, 104),
                baseline_extent: read(&metrics, 112),
                maximum_ascender: read(&metrics, 76),
                maximum_descender: read(&metrics, 80),
                external_leading: read(&metrics, 96),
            };
            1
        }
    }
}

extern "C" fn engine_bitmap_create(ps: &Gpi<'_>, flags: u32, request: &mut CreateBitmap<'_, '_>) -> i32 {
    // Both historical allocation flags use the same caller-owned raster in the native engine.
    i32::from(flags <= 3 && request.initialize(ps, 0).is_ok())
}

extern "C" fn engine_bitmap_delete(slot: &mut Option<Bitmap<'_>>) -> i32 {
    i32::from(delete_bitmap(slot).is_ok())
}

extern "C" fn engine_bitmap_scans(
    ps: &mut Gpi<'_>, bitmap: Option<&mut Bitmap<'_>>, rows: u16, scans: &mut BitmapScans<'_>, selector: u32,
) -> i32 {
    crate::gpi_files::bitmap_scans_for(ps, bitmap, 0, rows, scans, selector)
}

extern "C" fn engine_bitmap_parameters(bitmap: Option<&Bitmap<'_>>, out: &mut BitmapInfo) -> i32 {
    let Some(bitmap) = bitmap else { return 0; };
    *out = bitmap.info();
    1
}

extern "C" fn engine_visible_region(ps: &mut Gpi<'_>, out: &mut Option<RegionHandle>) -> i32 {
    if out.is_some() { return 0; }
    let Ok(Some(region)) = ps.create_visible_window_region() else { return 0; };
    *out = Some(region);
    1
}

extern "C" fn engine_create_dc<'a>(
    dc: &mut NativeDevice<'a, '_>, driver: &EngineString<'_>, reference: Option<&NativeDc<'_>>, storage: &mut DeviceOpen<'a>,
) -> *const () {
    if !driver.bytes.eq_ignore_ascii_case(b"DISPLAY") || dc.presentation().is_some() {
        return core::ptr::null();
    }
    let opened = match reference {
        Some(reference) if reference.is_open() => dc.open(OD_MEMORY, storage),
        Some(_) => return core::ptr::null(),
        None => crate::gpi_window_dc::open_engine_display(dc.device_slot()),
    };
    if opened.is_err() { return core::ptr::null(); }
    if dc.create(dcpu32_gpi::Point::default(), PU_PELS | GPIF_LONG | GPIA_ASSOC).is_err() {
        let _ = dc.close();
        return core::ptr::null();
    }
    dc.device_slot().handle()
}

extern "C" fn engine_delete_dc<'a>(
    dc: &mut NativeDevice<'a, '_>, handle: *const (), released: &mut Option<Bitmap<'a>>,
) -> i32 {
    i32::from(dc.close_engine_dc(handle, released).is_ok())
}

extern "C" fn engine_set_origin(ps: &mut Gpi<'_>, origin: &dcpu32_gpi::Point) -> i32 {
    i32::from(ps.set_dc_origin(*origin).is_ok())
}

extern "C" fn engine_query_origin(ps: &Gpi<'_>, out: &mut dcpu32_gpi::Point) {
    *out = ps.dc_origin();
}

extern "C" fn engine_fill_color(ps: &mut Gpi<'_>, color: i32) -> i32 {
    i32::from(dcpu32_gpi::pmgre::set_engine_fill_color(ps, color).is_ok())
}

extern "C" fn engine_fill_pattern<'a>(ps: &mut Gpi<'a>, bitmap: Option<&'a Bitmap<'a>>) -> i32 {
    i32::from(bitmap.is_some_and(|bitmap| dcpu32_gpi::pmgre::set_engine_fill_pattern(ps, bitmap).is_ok()))
}

extern "C" fn engine_take_bounds(ps: &mut Gpi<'_>, out: &mut Rect) -> i32 {
    *out = ps.take_user_bounds();
    1
}

extern "C" fn engine_process_control(ps: &mut Gpi<'_>, mask: u32, flags: u32) -> i32 {
    i32::from(dcpu32_gpi::pmgre::set_process_control(ps, mask, flags).is_ok())
}

extern "C" fn set_scan_table<'a>(
    layout: &mut KeyboardLayout<'a>, selector: u16, table: Option<&'a KeyboardScanTable>,
    previous: &mut Option<&'a KeyboardScanTable>,
) -> i32 {
    let Some(kind) = ScanTableKind::from_selector(selector) else { return -1; };
    let Ok(value) = layout.exchange(kind, table) else { return -1; };
    *previous = value;
    1
}

extern "C" fn query_scan_table<'a>(
    layout: &KeyboardLayout<'a>, selector: u16, table: &mut Option<&'a KeyboardScanTable>,
) -> i32 {
    let Some(kind) = ScanTableKind::from_selector(selector) else { return -1; };
    *table = layout.query(kind);
    1
}

extern "C" fn scan_id_from_virtual_key(layout: &KeyboardLayout<'_>, key: u16) -> u16 {
    layout.scan_id(key)
}

extern "C" fn create_heap(options: &HeapOptions, out: &mut Option<NativeHeap>) -> u32 {
    if out.is_some() { return 0; }
    *out = NativeHeap::new(options);
    u32::from(out.is_some())
}

extern "C" fn destroy_heap(out: &mut Option<NativeHeap>) -> u32 {
    u32::from(out.take().is_none())
}

extern "C" fn available_heap_memory(heap: Option<&mut NativeHeap>, compact: u32) -> usize {
    heap.map_or(usize::MAX, |heap| heap.largest_free(compact != 0))
}

extern "C" fn allocate_heap_memory(heap: Option<&mut NativeHeap>, size: usize) -> u32 {
    heap.map_or(0, |heap| heap.allocate(size))
}

extern "C" fn resize_heap_memory(heap: Option<&mut NativeHeap>, block: u32, old: usize, new: usize) -> u32 {
    heap.map_or(0, |heap| heap.resize(block, old, new))
}

extern "C" fn free_heap_memory(heap: Option<&mut NativeHeap>, block: u32, size: usize) -> u32 {
    if heap.is_some_and(|heap| heap.release(block, size)) { 0 } else { block }
}

extern "C" fn lock_heap(heap: Option<&mut NativeHeap>) -> *mut u8 {
    heap.map_or(core::ptr::null_mut(), NativeHeap::base_address)
}

extern "C" fn msg_semaphore_wait(
    thread: &mut Thread<'_>, request: &dcpu32_win_user::pmwin::MsgSemaphoreWait<'_>, ready: &mut u16,
) -> u32 {
    msg_semaphore_wait_inner(thread, request.descriptors, request.timeout_ms, ready).err().unwrap_or_default()
}

fn msg_semaphore_wait_inner(
    thread: &mut Thread<'_>, descriptors: &[i32], timeout_ms: i32, ready: &mut u16,
) -> Result<(), u32> {
    use dcpu32_user::{poll::{POLLERR, POLLHUP, POLLNVAL}, time::monotonic_micros, EBADF, EINVAL, ETIMEDOUT};

    const MAX_SEMAPHORES: usize = 15;
    if !(1..=MAX_SEMAPHORES).contains(&descriptors.len()) || timeout_ms < -1 {
        return Err(EINVAL);
    }
    let queue = window::queue_descriptor(thread);
    if descriptors.iter().any(|&fd| fd < 0 || queue.is_some_and(|(_, queue_fd)| queue_fd == fd)) {
        return Err(EBADF);
    }
    let mut fds = [PollFd::new(-1, POLLIN); MAX_SEMAPHORES + 1];
    let (semaphores, queue_fds) = fds[..descriptors.len() + 1].split_at_mut(descriptors.len());
    for (item, &fd) in semaphores.iter_mut().zip(descriptors) { item.fd = fd; }
    queue_fds[0].fd = queue.map_or(-1, |(_, fd)| fd);
    let deadline = if timeout_ms > 0 {
        Some(monotonic_micros()?.saturating_add(timeout_ms as u64 * 1000))
    } else {
        None
    };
    let fds = &mut fds[..descriptors.len() + 1];
    loop {
        if let Some((_, fd)) = queue {
            if window::queue_descriptor(thread) != queue { return Err(EBADF); }
            write_record(fd, &wire::select(0, 0, wire::SENT_ONLY))?;
        }
        let remaining = match deadline {
            Some(deadline) => deadline.saturating_sub(monotonic_micros()?).div_ceil(1000) as i32,
            None => timeout_ms,
        };
        if poll(fds, remaining)? == 0 { return Err(ETIMEDOUT); }
        let (semaphores, queue_fds) = fds.split_at(descriptors.len());
        if semaphores.iter().any(|fd| fd.revents & POLLNVAL != 0) { return Err(EBADF); }
        if let Some(index) = semaphores.iter().position(|fd| fd.revents & POLLIN != 0) {
            *ready = index as u16;
            return Ok(());
        }
        if semaphores.iter().any(|fd| fd.revents & (POLLERR | POLLHUP) != 0) {
            return Err(EBADF);
        }
        if remaining == 0 { return Err(ETIMEDOUT); }
        let Some(queue) = queue.filter(|_| queue_fds[0].revents & POLLIN != 0) else { return Err(EIO); };
        receive_sent_record(thread, queue)?;
    }
}

extern "C" fn translate_keyboard_message(
    state: &mut dcpu32_win_user::pmwin::KeyboardTranslation, layout: &KeyboardLayout<'_>,
    characters: &dcpu32_win_user::pmwin::KeyboardCharacterTable,
    composition: &dcpu32_win_user::pmwin::KeyboardComposition<'_>, message: &mut Message,
) -> u32 {
    u32::from(state.translate(layout, characters, composition.dead_keys, message))
}

extern "C" fn load_character_table(
    fd: i32, page: u16, out: &mut Option<dcpu32_win_user::pmwin::KeyboardCharacterTable>,
) -> i32 {
    use dcpu32_user::encoding::pm::{CodePage, DEFAULT};
    use dcpu32_win_user::pmwin::KeyboardCharacterTable;

    let table = if fd == -1 {
        let page = if page == 0 { DEFAULT as u16 } else { page };
        let Some(destination) = CodePage::from_id(u32::from(page)) else { return 0; };
        let glyph_page = CodePage::from_id(850).unwrap();
        Some(KeyboardCharacterTable::system(page, |glyph| match (page, glyph) {
            (_, 0 | 255) | (437, 189 | 190) => 0,
            (437, 239) => 39,
            (437, 247) => b',',
            (437, 249) => b'"',
            _ => glyph_page.decode(glyph).and_then(|value| destination.encode(value)).unwrap_or_default(),
        }))
    } else {
        let Some(module) = window::read_resource_module(fd) else { return 0; };
        KeyboardCharacterTable::from_resource(&module, page)
    };
    let Some(table) = table else { return 0; };
    *out = Some(table);
    1
}

extern "C" fn load_scan_table(
    fd: i32, keyboard: u16, country: u16, selector: u16, out: &mut Option<KeyboardScanTable>,
) -> i32 {
    let Some(kind) = ScanTableKind::from_selector(selector) else { return 0; };
    let default = |value| matches!(value, 1 | u16::MAX);
    let table = if fd == -1 && default(keyboard) && default(country) {
        Some(KeyboardScanTable::system(kind))
    } else {
        let (Ok(keyboard), Ok(country)) = (u8::try_from(keyboard), u8::try_from(country)) else { return 0; };
        let Some(module) = window::read_resource_module(fd) else { return 0; };
        KeyboardScanTable::from_resource(&module, kind, u16::from_be_bytes([keyboard, country]))
    };
    let Some(table) = table else { return 0; };
    *out = Some(table);
    1
}

extern "C" fn sync_start_program(program: &dcpu32_win_user::pmwin::SyncProgram<'_>) -> u32 {
    let arguments = if program.arguments.is_empty() { core::slice::from_ref(&program.path) } else { program.arguments };
    let Ok((reader, reporter)) = dcpu32_user::pipe2(O_CLOEXEC) else { return 0; };
    let pid = match dcpu32_user::fork() {
        Ok(0) => {
            let _ = close(reader);
            let _ = dcpu32_user::execve(program.path, arguments, program.environment);
            while write(reporter, &[1]) == Err(EINTR) {}
            dcpu32_user::exit(127);
        }
        Ok(pid) => pid,
        Err(_) => {
            let _ = close(reader);
            let _ = close(reporter);
            return 0;
        }
    };
    let _ = close(reporter);
    // Successful exec closes the child's writer. A failed exec reports one byte.
    let launched = loop {
        match read(reader, &mut [0]) {
            Err(EINTR) => (),
            result => break result == Ok(0),
        }
    };
    let _ = close(reader);
    loop {
        match dcpu32_user::waitpid(pid, 0) {
            Ok(_) => return u32::from(launched),
            Err(EINTR) => (),
            Err(_) => return 0,
        }
    }
}

extern "C" fn initialize_system() -> u32 {
    let command = dcpu32_user::ninep::HgcControl::InitializePm;
    u32::from(graphics_control(&[command as u8]).is_ok())
}

extern "C" fn switch_screen(to_text: u32) -> u32 {
    use dcpu32_user::ninep::HgcControl;
    let command = if to_text == 0 { HgcControl::Graphics } else { HgcControl::Text };
    u32::from(graphics_control(&[command as u8]).is_ok())
}

extern "C" fn query_hung_process(process: Option<&mut u32>, thread: Option<&mut u32>) -> u32 {
    let reply = open(wire::PATH, O_RDWR | O_CLOEXEC).ok().and_then(|fd| {
        let reply = queue_record::<8>(fd, &wire::window_relation(wire::QUERY_HUNG_PROCESS, 0, 0));
        let _ = close(fd);
        reply
    });
    let [pid, tid] = reply.unwrap_or([0; 8]).as_chunks::<4>().0.try_into().unwrap();
    if let Some(process) = process { *process = u32::from_le_bytes(pid); }
    if let Some(thread) = thread { *thread = u32::from_le_bytes(tid); }
    0
}

extern "C" fn lock_start_input(target: u32) -> u32 {
    use dcpu32_user::ninep::HgcControl;
    let mut command = [HgcControl::LockPmStartInput as u8, 0, 0, 0, 0];
    command[1..].copy_from_slice(&target.to_le_bytes());
    u32::from(graphics_control(&command).is_ok())
}

fn graphics_control(command: &[u8]) -> Result<(), u32> {
    let fd = open(b"/dev/hgcctl", O_WRONLY | O_CLOEXEC)?;
    let result = write_record(fd, command);
    let _ = close(fd);
    result
}

extern "C" fn retain_module_handle(handle: usize) -> u32 {
    dcpu32_user::dynamic::retain_handle(handle).err().unwrap_or(0)
}

extern "C" fn debug_break() {
    let _ = dcpu32_user::signal::raise(dcpu32_user::signal::SIGTRAP);
}

fn device_rect(rect: RectL) -> Rect {
    let rect = rect.word_coordinates();
    Rect::new(rect.left, rect.bottom, rect.right, rect.top)
}

extern "C" fn fill_rect(ps: Option<&mut Gpi<'_>>, rect: Option<&RectL>, color: i32) -> u32 {
    let (Some(ps), Some(rect)) = (ps, rect) else { return 0; };
    if (-26..=-10).contains(&color) {
        let Some(colors) = window::system_colors() else { return 0; };
        ps.set_system_colors(colors);
    }
    u32::from(ps.fill_device_rectangle(device_rect(*rect), color).is_ok())
}

extern "C" fn invert_rect(ps: Option<&mut Gpi<'_>>, rect: Option<&RectL>) -> u32 {
    let (Some(ps), Some(rect)) = (ps, rect) else { return 0; };
    ps.invert_device_rectangle(device_rect(*rect));
    1
}

extern "C" fn draw_border(
    thread: &Thread<'_>, ps: Option<&mut Gpi<'_>>, rect: Option<&RectL>, mut x: i32, mut y: i32,
    mut foreground: i32, background: i32, flags: u32,
) -> u32 {
    let (Some(ps), Some(rect)) = (ps, rect) else { return 0; };
    if flags & !(DB_ROP | DB_INTERIOR | DB_AREAATTRS | DB_STANDARD | DB_DLGBORDER) != 0 {
        thread.record_error(0x0008_1019, &[c"WinDrawBorder received an invalid flag."]);
        return 0;
    }
    let operation = flags & DB_ROP;
    let dialog = flags & DB_DLGBORDER != 0;
    let mut mix = match operation {
        DB_PATCOPY => MixMode::Overwrite,
        DB_PATINVERT => MixMode::Xor,
        DB_DESTINVERT => MixMode::Invert,
        DB_AREAMIXMODE => ps.mix(),
        _ => {
            thread.record_error(0x0008_2068, &[c"WinDrawBorder received an invalid mix option."]);
            return 0;
        }
    };
    if dialog {
        x = window::query_sys_value(HWND_DESKTOP, 28);
        y = window::query_sys_value(HWND_DESKTOP, 29);
        foreground = if operation == DB_PATINVERT { -22 } else { -23 };
        mix = MixMode::Overwrite;
    } else {
        if x < 0 || y < 0 {
            thread.record_error(0x0008_2068, &[c"WinDrawBorder received a negative side width."]);
            return 0;
        }
        if flags & DB_STANDARD != 0 {
            x = x.saturating_mul(window::query_sys_value(HWND_DESKTOP, 26));
            y = y.saturating_mul(window::query_sys_value(HWND_DESKTOP, 27));
        }
    }
    let background = if dialog && flags & DB_INTERIOR == 0 { foreground } else { background };
    let colors = (dialog || flags & DB_AREAATTRS == 0).then_some((foreground, background));
    let (ink, paper) = colors.unwrap_or_else(|| (ps.foreground(), ps.background()));
    if mix != MixMode::Invert && mix != MixMode::Leave
        && [ink, paper].iter().any(|color| (-26..=-10).contains(color))
    {
        let Some(colors) = window::system_colors() else { return 0; };
        ps.set_system_colors(colors);
    }
    u32::from(ps.draw_device_border(device_rect(*rect), dcpu32_gpi::Point::new(x, y), colors,
        mix, flags & DB_INTERIOR != 0, !dialog).is_ok())
}

unsafe extern "C" fn draw_bitmap(
    ps: Option<&mut Gpi<'_>>, bitmap: Option<&Bitmap<'_>>, source: Option<&RectL>,
    destination: *const Point, foreground: i32, background: i32, flags: u32,
) -> u32 {
    let (Some(ps), Some(bitmap)) = (ps, bitmap) else { return 0; };
    if destination.is_null() || flags & !(DBM_INVERT | DBM_HALFTONE | DBM_STRETCH | DBM_IMAGEATTRS) != 0 {
        return 0;
    }
    let info = bitmap.parameters();
    let source = source.copied().map_or_else(
        || Rect::new(0, 0, i32::from(info.width), i32::from(info.height)),
        device_rect,
    );
    let destination = if flags & DBM_STRETCH != 0 {
        device_rect(unsafe { destination.cast::<RectL>().read() })
    } else {
        let point = unsafe { destination.read() };
        let x = i32::from(point.x as i16);
        let y = i32::from(point.y as i16);
        Rect::new(x, y, x + source.right - source.left, y + source.top - source.bottom)
    };
    let colors = (info.bits == 1 && flags & DBM_IMAGEATTRS == 0).then_some((foreground, background));
    if colors.is_some() && [foreground, background].iter().any(|color| (-26..=-10).contains(color)) {
        let Some(colors) = window::system_colors() else { return 0; };
        ps.set_system_colors(colors);
    }
    u32::from(ps.draw_device_bitmap(bitmap, source, destination, colors, flags & DBM_INVERT != 0,
        flags & DBM_HALFTONE != 0).is_ok())
}

fn owner() -> Option<(u32, u32)> {
    let thread = thread_self();
    (thread != 0).then_some((getpid().ok()?, thread))
}

extern "C" fn load_bitmap(
    thread: &Thread<'_>, ps: Option<&Gpi<'_>>, fd: i32, id: u16, width: i32, height: i32,
    output: &mut LoadBitmap<'_, '_>,
) -> u32 {
    let Some(ps) = ps else {
        thread.record_error(0x0008_207f, &[c"GpiLoadBitmap requires a presentation space."]);
        return 0;
    };
    let (Ok(width), Ok(height)) = (u16::try_from(width), u16::try_from(height)) else {
        thread.record_error(0x0008_2048, &[c"GpiLoadBitmap received an invalid bitmap dimension."]);
        return 0;
    };
    let module = window::read_resource_module(fd);
    let Some(resource) = module.as_deref().and_then(|module| BitmapResource::from_module(module, id).ok().flatten()) else {
        thread.record_error(0x0008_200a, &[c"GpiLoadBitmap could not read the bitmap resource."]);
        return 0;
    };
    u32::from(output.initialize(ps, resource, width, height).is_ok())
}

extern "C" fn get_sys_bitmap(desktop: u32, id: u16, output: &mut LoadBitmap<'_, '_>) -> u32 {
    u32::from(matches!(desktop, DESKTOP_WINDOW | HWND_DESKTOP) && output.initialize_system(id).is_ok())
}

fn write_record(fd: i32, record: &[u8]) -> Result<(), u32> {
    loop {
        match write(fd, record) {
            Ok(length) if length == record.len() => return Ok(()),
            Err(EINTR) => continue,
            Err(error) => return Err(error),
            Ok(_) => return Err(EIO),
        }
    }
}

extern "C" fn set_last_error(thread: &Thread<'_>, _anchor: u32, error: u32) -> u32 {
    thread.set_last_error(error)
}

extern "C" fn get_last_error(thread: &Thread<'_>, _anchor: u32) -> u32 {
    thread.take_last_error()
}

extern "C" fn system_shutdown(thread: &Thread<'_>, anchor: u32) -> u32 {
    let Some(fd) = owner().and_then(|owner| thread.descriptor(anchor, owner)) else {
        thread.record_error(0x0008_104a, &[c"WinSystemShutdown requires an anchor block with a message queue."]);
        return 0;
    };
    let request = wire::window_relation(wire::BEGIN_SHUTDOWN, 0, 0);
    queue_reply(fd, &request).unwrap_or_default()
}

extern "C" fn cancel_shutdown(thread: &mut Thread<'_>, queue: u32, always: u32) -> u32 {
    if let Some((_, fd)) = window::queue_descriptor(thread) {
        let request = wire::window_relation(wire::CANCEL_SHUTDOWN, queue, u32::from(always != 0));
        if let Some(active) = queue_reply(fd, &request) {
            if active != 1 {
                window::deactivate_shutdown_window(thread, active);
            }
            return 1;
        }
    }
    thread.record_error(0x0008_1002, &[c"WinCancelShutdown requires the current thread's message queue."]);
    0
}

extern "C" fn get_error_info(thread: &Thread<'_>, _anchor: u32) -> *mut dcpu32_win_user::pmwin::ErrorInfo {
    thread.error_info()
}

extern "C" fn free_error_info(thread: &Thread<'_>, info: *const dcpu32_win_user::pmwin::ErrorInfo) -> u32 {
    u32::from(thread.free_error_info(info))
}

extern "C" fn initialize(thread: &mut Thread<'_>, options: u32) -> u32 {
    thread.initialize(options)
}

extern "C" fn terminate(thread: &mut Thread<'_>, anchor: u32) -> u32 {
    u32::from(thread.terminate(anchor))
}

extern "C" fn create(thread: &mut Thread<'_>, anchor: u32, count: i32) -> u32 {
    if !thread.can_create_queue(anchor, count) { return 0; }
    let Some(owner) = owner() else { return 0; };
    let Ok(descriptor) = open(wire::PATH, O_RDWR | O_CLOEXEC) else { return 0; };
    let mut lease = QueueLease { handle: 0, descriptor, owner, close: window::close_queue };
    let mut handle = [0; 4];
    if write_record(descriptor, &wire::bind(owner.1, count as u32)).is_err()
        || read(descriptor, &mut handle) != Ok(handle.len())
    {
        return 0;
    }
    lease.handle = u32::from_le_bytes(handle);
    let queue = thread.bind_queue(lease);
    if queue != 0 { thread.bind_window_state(window::registered_window_state); }
    queue
}

extern "C" fn destroy(thread: &mut Thread<'_>, queue: u32) -> u32 {
    let Some(fd) = owner().and_then(|owner| thread.descriptor_by_queue(queue, owner)) else {
        return 0;
    };
    window::notify_queue_destroy(thread, (queue, fd));
    if window::queue_descriptor(thread) != Some((queue, fd)) { return 1; }
    if window::write_visibility_change(thread, (queue, fd), &wire::select(0, 0, wire::DESTROY)).is_err() { return 0; }
    u32::from(thread.destroy_queue(queue))
}

extern "C" fn post(_thread: &mut Thread<'_>, queue: u32, id: u16, param1: u32, param2: u32, _stamp: &PostStamp) -> u32 {
    if window::local_frame_message(u32::from(id)) || window::local_control_message(u32::from(id)) { return 0; }
    send(&wire::post(queue, id, param1, param2))
}

extern "C" fn post_window(thread: &mut Thread<'_>, window: u32, id: u16, param1: u32, param2: u32) -> u32 {
    if window::local_frame_message(u32::from(id)) || window::local_control_message(u32::from(id)) { return 0; }
    if window == 0 {
        let Some(queue) = owner().and_then(|owner| thread.current_queue(owner)) else { return 0; };
        send(&wire::post(queue, id, param1, param2))
    } else {
        send(&wire::post_window(window, id, param1, param2))
    }
}

fn send(record: &[u8]) -> u32 {
    let Ok(fd) = open(wire::PATH, O_WRONLY | O_CLOEXEC) else { return 0; };
    let result = write_record(fd, record);
    let _ = close(fd);
    u32::from(result.is_ok())
}

extern "C" fn send_window(thread: &mut Thread<'_>, hwnd: u32, id: u16, first: usize, second: usize) -> usize {
    let Some(queue) = window::queue_descriptor(thread) else { return 0; };
    let mut message = SendHookMessage {
        param2: second, param1: first, id: u32::from(id), window: hwnd, model: PM_MODEL_2X,
    };
    if thread.has_send_hooks() {
        let intertask = window::session_window(hwnd) != dcpu32_win_user::pmwin::HWND_DESKTOP
            && thread.window_proc(hwnd).is_none();
        if intertask && window::query_window_process(thread, hwnd, None, None) == 0 { return 0; }
        thread.call_send_hooks(&mut message, intertask);
        if window::queue_descriptor(thread) != Some(queue) { return 0; }
    }
    let SendHookMessage { window: hwnd, id, param1: first, param2: second, .. } = message;
    if window::session_window(hwnd) == dcpu32_win_user::pmwin::HWND_DESKTOP {
        return window::desktop::procedure(thread, hwnd, id, first, second);
    }
    if let Some(proc) = thread.window_proc(hwnd) {
        return proc(thread, hwnd, id, first, second);
    }
    if window::local_frame_message(id) || window::local_control_message(id) { return 0; }
    let (Ok(id), Ok(first), Ok(second)) =
        (u16::try_from(id), u32::try_from(first), u32::try_from(second)) else { return 0; };
    let Ok(call) = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC) else { return 0; };
    let result = write_record(call, &wire::send_message(queue.0, hwnd, id, first, second))
        .and_then(|()| await_send(thread, Some(queue), call));
    let _ = close(call);
    result.unwrap_or_default() as usize
}

extern "C" fn broadcast_message(
    thread: &mut Thread<'_>, parent: u32, id: u16, first: u32, second: u32, flags: u16,
) -> u32 {
    if window::local_frame_message(u32::from(id)) || window::local_control_message(u32::from(id)) { return 0; }
    let Some(queue) = window::queue_descriptor(thread) else { return 0; };
    let parent = if parent == 0 { 1 } else { window::session_window(parent) };
    let record = wire::broadcast(queue.0, parent, id, first, second, flags);
    let Ok(call) = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC) else { return 0; };
    let result = write_record(call, &record).and_then(|()| await_send(thread, Some(queue), call));
    let _ = close(call);
    result.unwrap_or_default()
}

fn await_send(thread: &mut Thread<'_>, queue: Option<(u32, i32)>, call: i32) -> Result<u32, u32> {
    let answer = await_send_record::<{wire::SEND_RESULT_BYTES}>(thread, queue, call)?;
    Ok(u32::from_le_bytes(answer[4..].try_into().unwrap()))
}

fn await_send_record<const N: usize>(thread: &mut Thread<'_>, queue: Option<(u32, i32)>, call: i32) -> Result<[u8; N], u32> {
    loop {
        if let Some((_, fd)) = queue {
            if window::queue_descriptor(thread) != queue { return Err(EIO); }
            write_record(fd, &wire::select(0, 0, wire::SENT_ONLY))?;
        }
        let mut fds = [
            PollFd { fd: call, events: POLLIN, revents: 0 },
            PollFd { fd: queue.map_or(-1, |(_, fd)| fd), events: POLLIN, revents: 0 },
        ];
        match poll(&mut fds, -1) {
            Err(EINTR) => continue,
            other => { other?; }
        }
        if fds[0].revents & POLLIN != 0 {
            let mut answer = [0; N];
            match read(call, &mut answer) {
                Err(EINTR | EAGAIN) => continue,
                Ok(count) if count >= wire::SEND_RESULT_BYTES => {
                    let errno = u32::from_le_bytes(answer[..4].try_into().unwrap());
                    return if errno != 0 { Err(errno) }
                        else if count == N { Ok(answer) }
                        else { Err(EIO) };
                }
                Err(error) => return Err(error),
                _ => return Err(EIO),
            }
        }
        let Some(queue) = queue.filter(|_| fds[1].revents & POLLIN != 0) else { return Err(EIO); };
        receive_sent_record(thread, queue)?;
    }
}

fn receive_sent_record(thread: &mut Thread<'_>, queue: (u32, i32)) -> Result<(), u32> {
    let mut bytes = [0; wire::SEND_BYTES];
    match read(queue.1, &mut bytes) {
        Ok(count) if count == bytes.len() => dispatch_sent(thread, queue, &bytes),
        Err(EINTR | EAGAIN) => (),
        Err(error) => return Err(error),
        _ => return Err(EIO),
    }
    Ok(())
}

extern "C" fn in_send_message(thread: &Thread<'_>, _anchor: u32) -> u32 {
    u32::from(thread.in_send_message())
}

fn dispatch_sent(thread: &mut Thread<'_>, queue: (u32, i32), bytes: &[u8]) {
    let [token, hwnd, id, first, second] = bytes.as_chunks::<4>().0 else { unreachable!() };
    let hwnd = u32::from_le_bytes(*hwnd);
    let token = u32::from_le_bytes(*token);
    let id = u32::from_le_bytes(*id);
    let first = u32::from_le_bytes(*first);
    if id == wire::PM_CALC_FRAME_RECT {
        window::receive_calc_frame_rect(thread, hwnd, queue, token, first);
        return;
    }
    if id == wire::PM_WINDOW_POSITIONS {
        window::receive_window_positions(thread, hwnd, queue, token, first);
        return;
    }
    let result = match id {
        message if hwnd == 0 && matches!(message & !u32::from(u16::MAX),
            wire::SEND_QUEUE_PROC | wire::SEND_DEFAULT_QUEUE_PROC) =>
        {
            queue_proc::receive(thread, queue.0, message, first, u32::from_le_bytes(*second)) as u32
        }
        wire::PM_QUERY_TEXT_LENGTH => u32::from(window::query_text_length(thread, hwnd, true)),
        wire::PM_SET_WINDOW_TEXT => window::receive_set_text(thread, hwnd, queue.1, token, first),
        wire::PM_QUERY_WINDOW_TEXT => window::receive_query_text(thread, hwnd, queue.1, token, first, u32::from_le_bytes(*second)),
        wire::PM_NOTIFY_WINDOW_DESTROY => window::receive_window_destroy(thread, hwnd),
        message if window::local_frame_message(message) || window::local_control_message(message) => 0,
        _ => thread.dispatch_sent(hwnd, id, first as usize, u32::from_le_bytes(*second) as usize) as u32,
    };
    if window::queue_descriptor(thread) == Some(queue) {
        let _ = write_record(queue.1, &wire::sent_reply(token, result));
    }
}

fn queue_reply(fd: i32, request: &[u8]) -> Option<u32> {
    queue_record(fd, request).map(u32::from_le_bytes)
}

fn queue_record<const N: usize>(fd: i32, request: &[u8]) -> Option<[u8; N]> {
    write_record(fd, request).ok()?;
    read_record(fd)
}

fn read_record<const N: usize>(fd: i32) -> Option<[u8; N]> {
    let mut reply = [0; N];
    loop {
        match read(fd, &mut reply) {
            Ok(length) if length == reply.len() => return Some(reply),
            Err(EINTR) => continue,
            _ => return None,
        }
    }
}

extern "C" fn start_timer(thread: &Thread<'_>, anchor: u32, hwnd: u32, id: u16, milliseconds: u32) -> u32 {
    owner().and_then(|owner| thread.descriptor(anchor, owner))
        .and_then(|fd| queue_reply(fd, &wire::start_timer(hwnd, id, milliseconds))).unwrap_or(0)
}

extern "C" fn stop_timer(thread: &Thread<'_>, anchor: u32, hwnd: u32, id: u16) -> u32 {
    u32::from(owner().and_then(|owner| thread.descriptor(anchor, owner)).is_some_and(|fd| {
        write_record(fd, &wire::window_request(id, 0, wire::STOP_TIMER, hwnd)).is_ok()
    }))
}

fn receive(
    thread: &mut Thread<'_>, anchor: u32, window: u32, first: u16, last: u16, op: u32,
    block: bool, modal: Option<u32>,
) -> Option<Message> {
    let fd = thread.descriptor(anchor, owner()?)?;
    let queue = window::queue_descriptor(thread)?;
    let mut bytes = [0; wire::MESSAGE_BYTES];
    let hook_flags = match op {
        wire::GET | wire::GET_WITH_SOURCE => Some(PM_REMOVE),
        wire::PEEK_WITH_SOURCE => Some(PM_NOREMOVE),
        _ => None,
    };
    loop {
        if window::queue_descriptor(thread) != Some(queue)
            || modal.is_some_and(|hwnd| !window::dialog::running(thread, hwnd))
        {
            return None;
        }
        if window == 0 {
            write_record(fd, &wire::select(first, last, op)).ok()?;
        } else {
            write_record(fd, &wire::window_request(first, last, op, window)).ok()?;
        }
        if block {
            let timeout = queue_reply(fd, &wire::window_request(0, 0, wire::TIMER_WAIT, 0))? as i32;
            let mut fds = [PollFd { fd, events: POLLIN, revents: 0 }];
            if poll(&mut fds, timeout).ok()? == 0 {
                continue;
            }
            if fds[0].revents & POLLIN == 0 {
                return None;
            }
        }
        match read(fd, &mut bytes) {
            Ok(count) if count == bytes.len() => {
                let wire = wire::Message::from_bytes(bytes);
                let mut message = Message { window: wire.window, id: wire.id & !wire::HARDWARE_KEY,
                    param1: wire.first, param2: wire.second, time: wire.time, x: wire.x, y: wire.y };
                thread.record_message(message);
                if wire.id & wire::HARDWARE_KEY != 0 {
                    window::accelerator::translate_input(thread, &mut message);
                }
                if hook_flags.is_some_and(|flags| thread.call_message_hooks(MessageHookKind::Input, &mut message, flags)) {
                    // Repeat the same selection. A peek leaves the original
                    // record queued, including when a callback rejects it.
                    continue;
                }
                return Some(message);
            }
            Ok(wire::SEND_BYTES) => dispatch_sent(thread, queue, &bytes[..wire::SEND_BYTES]),
            Err(EAGAIN) if block => continue,
            _ => return None,
        }
    }
}

extern "C" fn peek(
    thread: &mut Thread<'_>, anchor: u32, output: Option<&mut Message>,
    window: u32, first: u16, last: u16, flags: u32,
) -> u32 {
    let Some(output) = output else { return 0 };
    let op = if flags & PM_REMOVE != 0 { wire::GET_WITH_SOURCE } else { wire::PEEK_WITH_SOURCE };
    let Some(message) = receive(thread, anchor, window, first, last, op, false, None) else { return 0 };
    *output = message;
    1
}

extern "C" fn get(
    thread: &mut Thread<'_>, anchor: u32, output: Option<&mut Message>, window: u32, first: u16, last: u16,
) -> u32 {
    let Some(output) = output else { return 0; };
    let Some(message) = receive(thread, anchor, window, first, last, wire::GET_WITH_SOURCE, true, None) else { return 0; };
    *output = message;
    u32::from(message.id != WM_QUIT)
}

extern "C" fn wait(thread: &mut Thread<'_>, anchor: u32, first: u16, last: u16) -> u32 {
    u32::from(receive(thread, anchor, 0, first, last, wire::WAIT, true, None).is_some())
}

extern "C" fn query_pos(thread: &Thread<'_>, anchor: u32, output: Option<&mut Point>) -> u32 {
    if owner().and_then(|owner| thread.descriptor(anchor, owner)).is_none() { return 0; }
    let (Some(stamp), Some(output)) = (thread.last_message(anchor), output) else {
        return 0;
    };
    *output = Point::new(stamp.x, stamp.y);
    1
}

extern "C" fn get_current_time(_anchor: u32) -> u32 {
    dcpu32_user::time::monotonic_micros().map_or(0, |time| (time / 1_000) as u32)
}

extern "C" fn query_time(thread: &Thread<'_>, anchor: u32) -> u32 {
    if owner().and_then(|owner| thread.descriptor(anchor, owner)).is_none() { return 0; }
    thread.last_message(anchor).map_or(0, |stamp| stamp.time)
}
