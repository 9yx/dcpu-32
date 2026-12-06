use dcpu32_gdi::{Rect, Region};

use super::{pm_queue, FrameSink, GraphicsExport, EBUSY, EINVAL, ENOENT, EPERM, HGC_HEIGHT,
    HGC_STRIDE, HGC_WIDTH, HWND_THREADCAPTURE};

pub(super) struct TrackingRect {
    pub queue: u32,
    window: u32,
    process: u32,
    border: [i32; 2],
    hps_clip: Option<(u32, Region)>,
    rect: Option<Rect>,
    pub hidden: u32,
    owns_update_lock: bool,
}

#[derive(Clone, Copy)]
pub(super) struct TrackingOverlay {
    rect: Rect,
    border: [i32; 2],
}

impl<D: FrameSink> GraphicsExport<'_, D> {
    pub(super) fn pm_track_request(&mut self, queue: u32, op: u32, bytes: &[u8]) -> Result<usize, u32> {
        let process = self.pm_queues.owner_for_window_request(queue)?;
        match op {
            pm_queue::BEGIN_TRACK_RECT => {
                if !self.display.graphics_mode() { return Err(EINVAL); }
                let (header, clip) = bytes.split_at_checked(pm_queue::TRACK_RECT_HEADER_BYTES).ok_or(EINVAL)?;
                let [hwnd, _, hps, x, y] = header.as_chunks::<4>().0 else { unreachable!() };
                let [window, hps] = [*hwnd, *hps].map(u32::from_le_bytes);
                let border = [*x, *y].map(i32::from_le_bytes);
                if border.iter().any(|&width| width <= 0) { return Err(EINVAL); }
                if window != 1 && self.windows.pm_queue(window) != Some(queue) { return Err(EPERM); }
                if self.pm_track.is_some() || self.windows.pm_capture().is_some() || self.windows.capture().is_some() {
                    return Err(EBUSY);
                }
                let hps_clip = if hps == 0 && clip.is_empty() {
                    None
                } else {
                    if self.windows.pm_map_offset(hps, 1).is_none() { return Err(ENOENT); }
                    let (rects, tail) = clip.as_chunks::<16>();
                    if !tail.is_empty() || rects.len() > Region::RECTANGLE_LIMIT { return Err(EINVAL); }
                    let mut region = Region::EMPTY;
                    region.load_disjoint_rects(rects.iter().map(|rect| rect_words(rect))).map_err(|_| EINVAL)?;
                    Some((hps, region))
                };
                if !self.windows.pm_update_lock_available(queue) { return Err(EBUSY); }
                let owns_update_lock = self.windows.pm_update_unlocked();
                if owns_update_lock {
                    self.windows.lock_pm_update(process, queue, window, [HGC_WIDTH as i32, HGC_HEIGHT as i32])?;
                }
                self.windows.set_pm_capture(process, queue, HWND_THREADCAPTURE)?;
                self.input.retain(|input, offered| offered || !matches!(input, super::SessionInput::Pointer(_)));
                self.pm_track = Some(TrackingRect {
                    queue, window, process, border, hps_clip, rect: None, hidden: 0, owns_update_lock,
                });
                let [left, right] = if self.mouse_button_swap != 0 { [0x75, 0x72] } else { [0x72, 0x75] };
                let release = match self.pointer_buttons.trailing_zeros() {
                    0 => left,
                    1 => right,
                    2 => 0x78,
                    _ => 0,
                };
                self.pm_queues.set_reply(queue, release);
            }
            pm_queue::UPDATE_TRACK_RECT => {
                let [header, rect] = bytes.split_at_checked(8).map(|(header, rect)| [header, rect]).ok_or(EINVAL)?;
                if header[..4] != [0; 4] || rect.len() != 16 { return Err(EINVAL); }
                let track = self.pm_track.as_mut().filter(|track| track.queue == queue).ok_or(ENOENT)?;
                let rect = rect_words(rect.try_into().unwrap());
                if rect.is_empty() { return Err(EINVAL); }
                track.rect = Some(rect);
            }
            pm_queue::END_TRACK_RECT => {
                if bytes != pm_queue::select(0, 0, pm_queue::END_TRACK_RECT) { return Err(EINVAL); }
                if !self.pm_track.as_ref().is_some_and(|track| track.queue == queue) { return Err(ENOENT); }
                self.release_track_rect();
                if self.display.graphics_mode() {
                    if let Ok(now) = (self.message_clock)() { let _ = self.route_pointer(0, now, true); }
                }
            }
            _ => return Err(EINVAL),
        }
        Ok(bytes.len())
    }

    pub(super) fn reap_track_rect(&mut self) {
        let Some(track) = self.pm_track.as_ref().filter(|track| !self.windows.pm_exists(track.window)) else { return; };
        let queue = track.queue;
        self.release_track_rect();
        if let Ok(now) = (self.message_clock)() {
            let _ = self.post_pm_input_to(queue, 0, pm_queue::CANCEL_TRACK_RECT_MESSAGE, 0, 0, now);
        }
    }

    pub(super) fn reset_track_rect(&mut self, process: u32) {
        if self.pm_track.as_ref().is_some_and(|track| track.process == process) {
            self.release_track_rect();
        }
    }

    fn release_track_rect(&mut self) {
        let Some(track) = self.pm_track.take() else { return; };
        let _ = self.windows.set_pm_capture(track.process, track.queue, 0);
        if track.owns_update_lock {
            let _ = self.windows.lock_pm_update(track.process, track.queue, 0, [HGC_WIDTH as i32, HGC_HEIGHT as i32]);
        }
    }

    pub(super) fn pm_show_track_rect(&mut self, process: u32, window: u32, show: bool) -> bool {
        let Some(track) = self.pm_track.as_mut().filter(|track| track.process == process && track.window == window)
            else { return false; };
        track.hidden = if show { track.hidden.saturating_sub(1) } else { track.hidden.saturating_add(1) };
        true
    }

    pub(super) fn erase_pm_track_rect(&mut self) {
        if let Some(overlay) = self.pm_track_overlay.take() {
            xor_tracking_rect(&mut self.display, &self.pm_track_clip, overlay);
        }
    }

    pub(super) fn compose_pm_track_rect(&mut self) {
        use crate::ninep::pm_window_dc::{PSF_CLIPSIBLINGS, PSF_LOCKWINDOWUPDATE};

        if self.pm_track_overlay.is_some() || !self.display.graphics_mode() { return; }
        let Some(track) = self.pm_track.as_ref().filter(|track| track.hidden == 0) else { return; };
        let Some(rect) = track.rect else { return; };
        let Some([x,y]) = self.windows.pm_map_offset(track.window, 1) else { return; };
        let screen = [HGC_WIDTH as i32, HGC_HEIGHT as i32];
        let flags = Some(PSF_CLIPSIBLINGS | PSF_LOCKWINDOWUPDATE);
        let clip = &mut self.pm_track_clip;
        if self.windows.pm_window_dc_geometry(track.window, true, flags, screen, clip).is_err() { return; }
        if let Some((hps, region)) = &track.hps_clip {
            let Some([dx,dy]) = self.windows.pm_map_offset(*hps, 1) else { return; };
            let Ok(region) = region.offset(dcpu32_gdi::Point::new(dx, dy)) else { return; };
            let Ok(intersection) = clip.intersection(&region) else { return; };
            *clip = intersection;
        }
        let rect = Rect::new(rect.left.saturating_add(x), rect.top.saturating_add(y),
            rect.right.saturating_add(x), rect.bottom.saturating_add(y));
        clip.intersect_rect(rect);
        if clip.rectangles().is_empty() { return; }
        let overlay = TrackingOverlay { rect, border: track.border };
        xor_tracking_rect(&mut self.display, clip, overlay);
        self.pm_track_overlay = Some(overlay);
    }
}

fn rect_words(bytes: &[u8; 16]) -> Rect {
    let &[l, b, r, t] = bytes.as_chunks::<4>().0 else { unreachable!() };
    let [l, b, r, t] = [l,b,r,t].map(i32::from_le_bytes);
    Rect::new(l,b,r,t)
}

fn xor_tracking_rect(display: &mut impl FrameSink, clip: &Region, overlay: TrackingOverlay) {
    let rect = overlay.rect;
    let [width, height] = overlay.border;
    let left = rect.left.saturating_add(width);
    let right = rect.right.saturating_sub(width);
    let bottom = rect.top.saturating_add(height);
    let top = rect.bottom.saturating_sub(height);
    let mut row = [0; HGC_STRIDE];
    for band in clip.rectangles() {
        for y in band.top..band.bottom {
            let scan = HGC_HEIGHT - 1 - y as usize;
            display.read_visible_row(scan, &mut row);
            for x in band.left..band.right {
                if x < left || x >= right || y < bottom || y >= top {
                    row[x as usize / 8] ^= 0x80 >> (x as usize % 8);
                }
            }
            display.write_visible_row(scan, &row);
        }
    }
}
