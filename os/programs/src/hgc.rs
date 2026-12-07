//! Conversion from COLORREF pixels to Sysmem-backed Hercules output.
#[cfg(target_arch = "dcpu32")]
use dcpu32_user::ninep::HgcControl;
use dcpu32_user::ninep::HGC_FRAME_BYTES;

/// The monitor receives a monochrome scanline stream, most significant bit first.
/// Quantize RGB luminance to black or the phosphor level at the device border.
pub fn pack_frame(pixels: &[u32], bytes: &mut [u8; HGC_FRAME_BYTES]) -> bool {
    pack_colors(pixels, bytes, |color| *color)
}

pub(crate) fn pack_colors<T>(
    pixels: &[T], bytes: &mut [u8; HGC_FRAME_BYTES], color: impl Fn(&T) -> u32,
) -> bool {
    if pixels.len() != bytes.len() * 8 {
        return false;
    }
    for (group, byte) in pixels.chunks_exact(8).zip(bytes) {
        *byte = 0;
        for pixel in group {
            *byte = (*byte << 1) | u8::from(pixel_is_lit(color(pixel)));
        }
    }
    true
}

fn pixel_is_lit(color: u32) -> bool {
    let r = color & 255;
    let g = (color >> 8) & 255;
    let b = (color >> 16) & 255;
    299 * r + 587 * g + 114 * b >= 128_000
}

/// Publish a presentation space through a Sysmem collection on the graphics export.
#[cfg(target_arch = "dcpu32")]
pub fn publish_gpi_frame(ps: &dcpu32_gpi::Gpi<'_>, frame: &mut [u8; HGC_FRAME_BYTES]) -> Result<(), u32> {
    use dcpu32_user::ninep::{HGC_WIDTH,HGC_HEIGHT};
    if (ps.width(),ps.height()) != (HGC_WIDTH as i32,HGC_HEIGHT as i32) {
        return Err(dcpu32_user::EINVAL);
    }
    let lit = monochrome_palette(ps.device_palette());
    for (out,group) in frame.iter_mut().zip(ps.pixels().chunks_exact(8)) {
        *out=group.iter().fold(0,|bits,&index|(bits<<1) | u8::from(lit[index as usize]));
    }
    control(HgcControl::Graphics)?;
    present_frame(&mut scanout()?, frame)
}

#[cfg(target_arch = "dcpu32")]
fn monochrome_palette(colors: &[dcpu32_gpi::Rgb]) -> [bool; 256] {
    let mut lit = [false; 256];
    for (out, rgb) in lit.iter_mut().zip(colors) {
        *out = pixel_is_lit(dcpu32_gdi::ColorRef::rgb(rgb.red, rgb.green, rgb.blue).raw());
    }
    lit
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn publish_pm_paint(
    hwnd: u32, damage: dcpu32_win_user::pmwin::RectL, ps: &dcpu32_gpi::Gpi<'_>,
) -> Result<(), u32> {
    use dcpu32_user::{allocator::Buffer, ninep::HGC_STRIDE, EBADF, EINVAL};

    let (width, height) = (ps.width(), ps.height());
    if damage.left < 0 || damage.bottom < 0 || damage.right > width || damage.top > height
        || damage.is_empty()
    {
        return Err(EINVAL);
    }
    let bounds = dcpu32_gdi::Rect::new(damage.left, height - damage.top, damage.right, height - damage.bottom);
    let stride = ((bounds.right - bounds.left) as usize).div_ceil(8);
    let lit = monochrome_palette(ps.device_palette());
    let mut pixels = Buffer::new();
    for y in bounds.top..bounds.bottom {
        let mut row = [0u8; HGC_STRIDE];
        let start = (y * width) as usize;
        for (x, &pel) in ps.pixels()[start + bounds.left as usize..start + bounds.right as usize].iter().enumerate() {
            if lit[pel as usize] {
                row[x / 8] |= 0x80 >> (x % 8);
            }
        }
        pixels.extend(&row[..stride])?;
    }
    let mut header = [0; dcpu32_user::ninep::USER_CHILD_LAYER_HEADER_BYTES];
    for (field, word) in header.chunks_exact_mut(4).zip([
        hwnd, bounds.left as u32, bounds.top as u32, bounds.right as u32, bounds.bottom as u32,
    ]) {
        field.copy_from_slice(&word.to_le_bytes());
    }
    publish_pm_pixels(&header, &pixels).or_else(|error| {
        if error != EBADF { return Err(error); }
        control(HgcControl::Graphics)?;
        publish_pm_pixels(&header, &pixels)
    })
}

#[cfg(target_arch = "dcpu32")]
fn publish_pm_pixels(header: &[u8], pixels: &[u8]) -> Result<(), u32> {
    use dcpu32_user::{getpid, pthread::Mutex, sysmem::{Collection, Constraints}};

    static LOCK: Mutex = Mutex::new();
    static mut CACHE: Option<(u32, Collection)> = None;
    let allocate = || Collection::create(
        Constraints::bytes(HGC_FRAME_BYTES as u32, HGC_FRAME_BYTES as u32), 0);
    let publish = |buffer: &mut Collection| {
        buffer.write_range(0, 0, pixels)?;
        buffer.present_layer(header)
    };
    let pid = getpid()?;
    // The mapping is shared within the process. Each write and its synchronous
    // publication must finish before another thread can overwrite the buffer.
    if LOCK.try_lock().is_err() {
        return publish(&mut allocate()?);
    }
    let cache = unsafe { &mut *core::ptr::addr_of_mut!(CACHE) };
    let result = (|| {
        if cache.as_ref().is_none_or(|(owner, _)| *owner != pid) {
            *cache = Some((pid, allocate()?));
        }
        let result = publish(&mut cache.as_mut().unwrap().1);
        if result.is_err() { *cache = None; }
        result
    })();
    let _ = LOCK.unlock();
    result
}

#[cfg(target_arch = "dcpu32")]
pub fn scanout() -> Result<dcpu32_user::sysmem::Collection, u32> {
    use dcpu32_user::ninep::{HGC_HEIGHT, HGC_WIDTH};
    use dcpu32_user::sysmem::{Collection, Constraints, HGC_SCANOUT, MONO1};

    Collection::create(Constraints::exact(MONO1, HGC_WIDTH as u32, HGC_HEIGHT as u32, 1),
        HGC_SCANOUT)
}

#[cfg(target_arch = "dcpu32")]
pub fn present_frame(
    buffers: &mut dcpu32_user::sysmem::Collection, frame: &[u8; HGC_FRAME_BYTES],
) -> Result<(), u32> {
    buffers.write(0, frame)?;
    buffers.present(0)
}

/// Publish one rendered USER frame and the local child geometry it covers.
#[cfg(target_arch = "dcpu32")]
pub fn write_user_frame(
    user: &mut dcpu32_win_user::User, buffers: &mut dcpu32_user::sysmem::Collection, pixels: &[u8; HGC_FRAME_BYTES],
) -> Result<(), dcpu32_win_user::Error> {
    use dcpu32_user::ninep::{
        HGC_HEIGHT, HGC_WIDTH, USER_BASE_COVERAGE, USER_BASE_COVERAGE_LIMIT, USER_CLIENT_BOUNDS_RECORD_BYTES,
    };
    use dcpu32_win_user::Error;

    let screen = dcpu32_gdi::Rect::new(0, 0, HGC_WIDTH as i32, HGC_HEIGHT as i32);
    let mut packet = [0; 1 + USER_BASE_COVERAGE_LIMIT * USER_CLIENT_BOUNDS_RECORD_BYTES];
    packet[0] = USER_BASE_COVERAGE;
    let mut end = 1;
    user.base_frame_children(|window, rect| {
        let rect = rect.intersection(screen);
        if rect.is_empty() {
            return Ok(());
        }
        let next = end + USER_CLIENT_BOUNDS_RECORD_BYTES;
        let record = packet.get_mut(end..next).ok_or(Error::Capacity)?;
        let words = [window.id, rect.left as u32, rect.top as u32, rect.right as u32, rect.bottom as u32];
        for (field, word) in record.chunks_exact_mut(4).zip(words) {
            field.copy_from_slice(&word.to_le_bytes());
        }
        end = next;
        Ok(())
    })?;
    crate::user_files::write_window_identity(&packet[..end])?;
    present_frame(buffers, pixels).map_err(Error::WindowSession)
}

/// Publish one packed, opaque child surface. Empty bounds withdraw its layer.
#[cfg(target_arch = "dcpu32")]
pub fn publish_child_layer(
    window: dcpu32_win_user::SessionWindow, bounds: dcpu32_gdi::Rect, pixels: &[u8],
) -> Result<(), u32> {
    publish_layer(window, bounds, pixels, None)
}

#[cfg(target_arch = "dcpu32")]
fn publish_layer(
    window: dcpu32_win_user::SessionWindow, bounds: dcpu32_gdi::Rect, pixels: &[u8],
    coverage: Option<&[u8]>,
) -> Result<(), u32> {
    use dcpu32_user::ninep::{
        USER_CHILD_LAYER_HEADER_BYTES, USER_CHILD_LAYER_MASKED, USER_CHILD_LAYER_MASKED_HEADER_BYTES,
    };
    use dcpu32_user::sysmem::{Collection, Constraints, MONO1};
    use dcpu32_user::{EINVAL, EPERM};

    if dcpu32_user::getpid()? != window.process {
        return Err(EPERM);
    }
    let screen = dcpu32_gdi::Rect::new(0, 0,
        dcpu32_user::ninep::HGC_WIDTH as i32, dcpu32_user::ninep::HGC_HEIGHT as i32);
    let len = if bounds == dcpu32_gdi::Rect::default() {
        0
    } else {
        if bounds.is_empty() || bounds.intersection(screen) != bounds {
            return Err(EINVAL);
        }
        ((bounds.right - bounds.left) as usize).div_ceil(8) * (bounds.bottom - bounds.top) as usize
    };
    if pixels.len() != len || coverage.is_some_and(|mask| len == 0 || mask.len() != len) {
        return Err(EINVAL);
    }
    let mut header = [0; USER_CHILD_LAYER_MASKED_HEADER_BYTES];
    let words = [window.id, bounds.left as u32, bounds.top as u32, bounds.right as u32, bounds.bottom as u32,
        USER_CHILD_LAYER_MASKED];
    for (field, word) in header.chunks_exact_mut(4).zip(words) {
        field.copy_from_slice(&word.to_le_bytes());
    }
    let header = if coverage.is_some() { &header[..] } else { &header[..USER_CHILD_LAYER_HEADER_BYTES] };
    let width = (bounds.right - bounds.left).max(1) as u32;
    let height = (bounds.bottom - bounds.top).max(1) as u32;
    let mut buffers = Collection::create(
        Constraints::exact(MONO1, width, height, 1 + u32::from(coverage.is_some())), 0)?;
    if len != 0 {
        buffers.write(0, pixels)?;
    }
    if let Some(mask) = coverage {
        buffers.write(1, mask)?;
    }
    buffers.present_layer(header)
}

/// The child process owns the backing bitmap at screen origin (0, 0).
#[cfg(target_arch = "dcpu32")]
pub struct HgcChildSurface<'a, 'pixels> {
    pub gdi: &'a mut dcpu32_gdi::Gdi<'pixels>,
    pub bitmap: dcpu32_gdi::BitmapHandle,
    pub packed: &'a mut [u8],
    /// Optional coverage in window-relative coordinates. Packing uses two planes.
    pub coverage: Option<&'a [dcpu32_gdi::Rect]>,
}

#[cfg(target_arch = "dcpu32")]
pub type HgcDialogSurface<'a, 'pixels> = HgcChildSurface<'a, 'pixels>;

/// Submit a foreign child's completed private bitmap to the HGC compositor.
#[cfg(target_arch = "dcpu32")]
pub fn publish_child_surface(
    user: &mut dcpu32_win_user::User, window: dcpu32_win_user::WindowHandle,
    surface: &mut HgcChildSurface<'_, '_>,
) -> Result<(), dcpu32_win_user::Error> {
    let bounds = child_surface_bounds(user, window, surface)?;
    publish_child_surface_bounds(user, window, bounds, surface)
}

#[cfg(target_arch = "dcpu32")]
fn child_surface_bounds(
    user: &dcpu32_win_user::User, window: dcpu32_win_user::WindowHandle,
    surface: &HgcChildSurface<'_, '_>,
) -> Result<dcpu32_gdi::Rect, dcpu32_win_user::Error> {
    use dcpu32_gdi::Rect;
    let bounds = user.foreign_child_bounds(window)?.ok_or(dcpu32_win_user::Error::InvalidWindow)?;
    let (width, height) = surface.gdi.bitmap_dimensions(surface.bitmap)?;
    let viewport = Rect::new(0, 0,
        width.min(dcpu32_user::ninep::HGC_WIDTH as u32) as i32,
        height.min(dcpu32_user::ninep::HGC_HEIGHT as u32) as i32);
    let bounds = bounds.intersection(viewport);
    Ok(if bounds.is_empty() { Rect::default() } else { bounds })
}

#[cfg(target_arch = "dcpu32")]
fn publish_child_surface_bounds(
    user: &mut dcpu32_win_user::User, window: dcpu32_win_user::WindowHandle,
    bounds: dcpu32_gdi::Rect, surface: &mut HgcChildSurface<'_, '_>,
) -> Result<(), dcpu32_win_user::Error> {
    use dcpu32_win_user::Error;
    let identity = user.session_window(window)?;
    if bounds.is_empty() {
        return publish_child_layer(identity, bounds, &[]).map_err(Error::WindowSession);
    }

    let HgcChildSurface { gdi, bitmap, packed, coverage } = surface;
    let (width, _) = gdi.bitmap_dimensions(*bitmap)?;
    let pixels = gdi.bitmap_pixels(*bitmap)?;
    let stride = ((bounds.right - bounds.left) as usize).div_ceil(8);
    let len = stride * (bounds.bottom - bounds.top) as usize;
    let required = if coverage.is_some() { 2 * len } else { len };
    let (output, mask) = packed.get_mut(..required).ok_or(Error::Capacity)?.split_at_mut(len);
    for (row, y) in output.chunks_exact_mut(stride).zip(bounds.top..bounds.bottom) {
        row.fill(0);
        let start = y as usize * width as usize + bounds.left as usize;
        let source = &pixels[start..start + (bounds.right - bounds.left) as usize];
        for (x, &color) in source.iter().enumerate() {
            if pixel_is_lit(color) {
                row[x / 8] |= 0x80 >> (x % 8);
            }
        }
    }
    if let Some(rectangles) = coverage {
        let window = user.get_window_rect(window)?;
        for (row, y) in mask.chunks_exact_mut(stride).zip(bounds.top..bounds.bottom) {
            row.fill(0);
            for x in bounds.left..bounds.right {
                let point = dcpu32_gdi::Point::new(
                    x.saturating_sub(window.left), y.saturating_sub(window.top),
                );
                if rectangles.iter().any(|rect| rect.contains(point)) {
                    let bit = (x - bounds.left) as usize;
                    row[bit / 8] |= 0x80 >> (bit % 8);
                }
            }
        }
        publish_layer(identity, bounds, output, Some(mask)).map_err(Error::WindowSession)
    } else {
        publish_child_layer(identity, bounds, output).map_err(Error::WindowSession)
    }
}

/// Run DialogBox with a private GDI surface and submit its completed paint batches.
#[cfg(target_arch = "dcpu32")]
pub fn session_dialog_box_on_hgc(
    user: &mut dcpu32_win_user::User,
    resources: &dcpu32_win_user::resources::Resources<'_>,
    resource: dcpu32_win_user::resources::ResourceId<'_>,
    spec: dcpu32_win_user::DialogSpec,
    owner: dcpu32_win_user::SessionWindow,
    surface: HgcDialogSurface<'_, '_>,
    mut wait: impl FnMut(&mut dcpu32_win_user::User) -> Result<bool, dcpu32_win_user::Error>,
    mut dispatch: impl FnMut(
        &mut dcpu32_win_user::User, dcpu32_win_user::Message, &mut dcpu32_gdi::Gdi<'_>, dcpu32_gdi::DcHandle,
    ) -> Result<(), dcpu32_win_user::Error>,
) -> Result<Option<i32>, dcpu32_win_user::DialogBoxError<dcpu32_win_user::Error>> {
    use dcpu32_win_user::{DialogBoxError, Error, WM_PAINT};
    use core::cell::{Cell, RefCell};

    // USER creates per-window display views during background erase and painting.
    let dc = surface.gdi.create_dc(dcpu32_gdi::DeviceProfile::MemoryRgb, surface.bitmap)
        .map_err(Error::from)?;
    let surface = RefCell::new(surface);
    let painted = Cell::new(false);
    let layer_visible = Cell::new(false);
    let result = crate::user_files::session_dialog_box(
        user, resources, resource, spec, owner,
        |user| {
            if let Some((dialog, _)) = user.foreign_dialog_surface(owner)? {
                let mut surface = surface.borrow_mut();
                let bounds = child_surface_bounds(user, dialog, &surface)?;
                let should_publish = if bounds.is_empty() { layer_visible.get() } else { painted.get() };
                if should_publish {
                    publish_child_surface_bounds(user, dialog, bounds, &mut surface)?;
                    layer_visible.set(!bounds.is_empty());
                    painted.set(false);
                }
            } else {
                layer_visible.set(false);
                painted.set(false);
            }
            wait(user)
        },
        |user, message| {
            let mut surface = surface.borrow_mut();
            dispatch(user, message, surface.gdi, dc)?;
            if message.id == WM_PAINT {
                if let Some((root, _)) = user.foreign_dialog_surface(owner)? {
                    if message.window.is_some_and(|window| window == root || user.is_child(root, window)) {
                        painted.set(true);
                    }
                }
            }
            Ok(())
        },
    );
    let gdi = surface.into_inner().gdi;
    let released = user.release_display_dcs(gdi, dc)
        .and_then(|()| gdi.delete_dc(dc).map_err(Error::from));
    match result {
        Err(error) => Err(error),
        Ok(value) => released.map(|()| value).map_err(DialogBoxError::Window),
    }
}

#[cfg(target_arch = "dcpu32")]
pub fn set_output_enabled(enabled: bool) -> Result<(), u32> {
    control(if enabled {
        HgcControl::Unblank
    } else {
        HgcControl::Blank
    })
}

#[cfg(target_arch = "dcpu32")]
fn control(command: HgcControl) -> Result<(), u32> {
    let fd = dcpu32_user::open(b"/dev/hgcctl", dcpu32_user::O_WRONLY)?;
    let written = crate::io::write_all(fd, &[command as u8]);
    let _ = dcpu32_user::close(fd);
    written
}

#[cfg(target_arch = "dcpu32")]
pub fn activate_device(activation: dcpu32_gdi::DeviceActivation<'_>) -> Result<(), u32> {
    use dcpu32_gdi::DeviceOpenMode;

    validate_device(&activation)?;
    match activation.mode {
        DeviceOpenMode::Information => dcpu32_user::stat(dcpu32_user::sysmem::SCANOUT_CONTROL).map(|_| ()),
        DeviceOpenMode::Display => control(HgcControl::Graphics),
    }
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn resume_device(activation: dcpu32_gdi::DeviceActivation<'_>) -> Result<u8, u32> {
    use dcpu32_user::{close, open, read, EIO, EINVAL, O_RDWR};

    validate_device(&activation)?;
    if activation.mode != dcpu32_gdi::DeviceOpenMode::Display {
        return Err(EINVAL);
    }
    let fd = open(b"/dev/hgcctl", O_RDWR)?;
    let result = (|| {
        crate::io::write_all(fd, &[HgcControl::Graphics as u8])?;
        let mut flags = [0];
        if read(fd, &mut flags)? != 1 {
            return Err(EIO);
        }
        Ok(flags[0])
    })();
    let _ = close(fd);
    result
}

#[cfg(target_arch = "dcpu32")]
fn validate_device(activation: &dcpu32_gdi::DeviceActivation<'_>) -> Result<(), u32> {
    if activation.request.profile != dcpu32_gdi::DeviceProfile::Hercules
        || activation
            .request
            .port
            .is_some_and(|port| port != b"/dev/hgc")
    {
        return Err(dcpu32_user::ENODEV);
    }
    Ok(())
}

#[cfg(target_arch = "dcpu32")]
pub fn deactivate_device(profile: dcpu32_gdi::DeviceProfile) -> Result<(), u32> {
    if profile != dcpu32_gdi::DeviceProfile::Hercules {
        return Err(dcpu32_user::ENODEV);
    }
    control(HgcControl::Text)
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn end_session(profile: dcpu32_gdi::DeviceProfile) -> Result<(), u32> {
    if profile != dcpu32_gdi::DeviceProfile::Hercules {
        return Err(dcpu32_user::ENODEV);
    }
    control(HgcControl::EndSession)
}
