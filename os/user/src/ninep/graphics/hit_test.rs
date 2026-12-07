use super::{
    pm_queue::{Message, HT_ERROR, HT_TRANSPARENT, WM_HITTEST},
    CallResult, FrameSink, GraphicsExport, SessionMessage, HGC_HEIGHT, HGC_WIDTH,
    MAX_WINDOWS, OEM_MESSAGE_BEEP,
};

#[derive(Clone, Copy)]
pub(super) struct PointerRoute {
    pub(super) queue: u32,
    pub(super) root: Option<u32>,
    pub(super) message: Message,
}

pub(super) struct PointerHitTest {
    route: PointerRoute,
    transparent: [u32; MAX_WINDOWS],
}

impl<D: FrameSink> GraphicsExport<'_, D> {
    pub(super) fn route_pm_pointer(&mut self, route: PointerRoute) -> Result<(), u32> {
        self.route_pm_pointer_message(route, [0; MAX_WINDOWS])
    }

    fn route_pm_pointer_message(
        &mut self, mut route: PointerRoute, transparent: [u32; MAX_WINDOWS],
    ) -> Result<(), u32> {
        let Some(root) = route.root else {
            return self.post_pm_input_message(route.queue, route.message);
        };
        if transparent[0] != 0 {
            let Some([dx, dy]) = self.windows.pm_map_offset(1, root) else { return Ok(()); };
            let point = [route.message.x + dx, route.message.y + dy];
            let screen = [HGC_WIDTH as i32, HGC_HEIGHT as i32];
            let Some(window) = self.windows.pm_window_at_point(root, point, true, screen,
                |candidate| !transparent.contains(&candidate))
            else { return Ok(()); };
            if window == 1 && route.message.id == u32::from(super::pm_queue::WM_MOUSEMOVE) {
                let position = [route.message.x, HGC_HEIGHT as i32 - 1 - route.message.y];
                if self.routed_pointer == position && self.pm_pointer_level.is_some()
                    && self.pm_track.is_none()
                    && self.windows.pm_capture().is_none() && self.windows.pm_system_modal().is_none()
                    && self.pointer_receiver(position[0], position[1], super::NO_POINTER_ATTEMPTS).is_none()
                {
                    self.pm_pointer.reset();
                }
                return Ok(());
            }
            let Some(queue) = self.windows.pm_queue(window) else { return Ok(()); };
            let [dx, dy] = self.windows.pm_map_offset(1, window).unwrap_or_default();
            route.queue = queue;
            route.message.window = window;
            route.message.first = u32::from((route.message.x + dx) as u16)
                | (u32::from((route.message.y + dy) as u16) << 16);
        }
        let window = route.message.window;
        let queue = route.queue;
        if !self.windows.pm_hit_test(window) {
            return if self.windows.pm_enabled(window) {
                self.post_pm_input_message(queue, route.message)
            } else {
                self.pm_pointer_error(route.message);
                Ok(())
            };
        }

        let process = self.pm_queues.bound_process(queue)?;
        let slot = match self.calls.open(0, 0) {
            Ok(slot) => slot,
            Err(_) => {
                self.pm_pointer_alarm();
                return Ok(());
            }
        };
        let call = SessionMessage { process, window, id: WM_HITTEST, wparam: route.message.first, lparam: 0 };
        if let Err(error) = self.calls.initiate_pm(slot, 0, queue, call) {
            self.calls.close(slot);
            return Err(error);
        }
        self.pm_pointer_hit_tests[usize::from(slot)] = Some(PointerHitTest { route, transparent });
        Ok(())
    }

    pub(super) fn advance_pm_pointer_routes(&mut self) {
        for index in 0..self.pm_pointer_hit_tests.len() {
            let Some(hit) = self.pm_pointer_hit_tests[index].as_ref() else { continue; };
            let slot = index as u8;
            if self.windows.pm_queue(hit.route.message.window) == Some(hit.route.queue)
                && self.calls.result_size(slot) == 0
            {
                continue;
            }
            let mut hit = self.pm_pointer_hit_tests[index].take().unwrap();
            let result = self.calls.result(slot);
            self.calls.close(slot);
            let mut message = hit.route.message;
            if !self.windows.pm_visible(message.window) || matches!(result, Ok(CallResult::Returned(0, HT_TRANSPARENT))) {
                if let Some(slot) = hit.transparent.iter_mut().find(|entry| **entry == 0) {
                    *slot = message.window;
                    let _ = self.route_pm_pointer_message(hit.route, hit.transparent);
                }
            } else if let Ok(CallResult::Returned(0, code)) = result {
                if let Ok(hit_code) = u16::try_from(code) {
                    message.second = (message.second & 0xffff_0000) | u32::from(hit_code);
                    let _ = self.post_pm_input_message(hit.route.queue, message);
                } else if code == HT_ERROR {
                    self.pm_pointer_error(message);
                }
            }
        }
    }

    fn pm_pointer_error(&self, message: Message) {
        if matches!(message.id, 0x71 | 0x74 | 0x77) {
            self.pm_pointer_alarm();
        }
    }

    fn pm_pointer_alarm(&self) {
        if let Some(speaker) = self.speaker {
            let [first, second] = OEM_MESSAGE_BEEP;
            let _ = speaker(first, second);
        }
    }
}

impl<D: FrameSink> GraphicsExport<'_, D> {
    pub(super) fn pm_point_hit_candidate(&mut self, queue: u32, bytes: &[u8]) -> Result<usize, u32> {
        use super::{pm_queue::{POINT_HIT_HEADER, POINT_HIT_LIMIT}, EINVAL};

        let (header, exclusions) = bytes.split_first_chunk::<POINT_HIT_HEADER>().ok_or(EINVAL)?;
        let [flags, _, root, x, y] = header.as_chunks::<4>().0 else { unreachable!() };
        let (exclusions, tail) = exclusions.as_chunks::<4>();
        let flags = u32::from_le_bytes(*flags);
        if !matches!(flags, 1 | 3) || !tail.is_empty() || exclusions.len() > POINT_HIT_LIMIT {
            return Err(EINVAL);
        }
        let process = self.pm_queues.query_process(queue)?;
        let root = u32::from_le_bytes(*root);
        let point = [*x, *y].map(|word| i32::from(i32::from_le_bytes(word) as i16));
        let screen = [HGC_WIDTH as i32, HGC_HEIGHT as i32];
        let candidate = self.windows.pm_window_at_point(root, point, true, screen,
            |window| !exclusions.contains(&window.to_le_bytes())).unwrap_or_default();
        let reply = if self.windows.pm_hit_test(candidate) {
            let [dx, dy] = self.windows.pm_map_offset(root, candidate).ok_or(EINVAL)?;
            [candidate as i32, 1, point[0] + dx, point[1] + dy]
        } else {
            if flags & 2 != 0 && candidate != 0 { self.lock_pm_window(process, candidate, true)?; }
            [candidate as i32, 0, 0, 0]
        };
        self.pm_queues.set_rect_reply(queue, reply);
        Ok(bytes.len())
    }
}
