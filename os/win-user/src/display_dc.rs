use dcpu32_gdi::{DcHandle, DeviceActivation, DeviceLifecycleError, DeviceProfile, DeviceRequest, Gdi, Region};

use crate::{windows::origin, ClassHandle, Error, Point, User, WindowHandle};

pub(crate) const MAX_COMMON_DCS: usize = 5;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ClassDcStyle {
    #[default]
    Common,
    /// CS_OWNDC. A client context belongs to one window.
    Own,
    /// CS_CLASSDC. Windows of the class take turns drawing with one context.
    Class,
}

#[derive(Clone, Copy)]
pub(crate) struct DisplayDc {
    window: Option<WindowHandle>,
    display: DcHandle,
    dc: DcHandle,
    active: bool,
    whole_window: bool,
    retired_paint: Option<u32>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum PersistentOwner {
    Window(WindowHandle),
    Class(ClassHandle),
}

#[derive(Clone, Copy)]
pub(crate) struct PersistentDc {
    owner: PersistentOwner,
    window: WindowHandle,
    display: DcHandle,
    dc: DcHandle,
    acquisitions: u32,
    retired_paint: Option<u32>,
}

impl User {
    /// Once class names are dropped, idle class contexts belong to their last dead window.
    pub(crate) fn retire_task_class_dcs(&mut self) {
        for stored in self.persistent_dcs.iter_mut().flatten() {
            if matches!(stored.owner, PersistentOwner::Class(_)) {
                stored.owner = PersistentOwner::Window(stored.window);
            }
        }
    }

    /// Suspend the display portion of the OEM layer, retaining its GDI DCs.
    pub fn disable_oem_layer<E>(
        &mut self,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
        disable: impl FnOnce(DeviceProfile) -> Result<(), E>,
    ) -> Result<(), DeviceLifecycleError<E>> {
        gdi.death(display, disable)?;
        self.oem_layer_suspended = true;
        self.pending_pointer_motion = None;
        self.decrement_cursor_count();
        self.discard_painted_caret();
        Ok(())
    }

    /// Resume the display and queue a redraw after the driver restores graphics mode.
    pub fn enable_oem_layer<E>(
        &mut self,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
        request: DeviceRequest<'_>,
        enable: impl FnOnce(DeviceActivation<'_>) -> Result<(), E>,
    ) -> Result<(), DeviceLifecycleError<E>> {
        gdi.resurrect_device_context(display, request, enable)?;
        self.reset_oem_input();
        self.oem_layer_suspended = false;
        self.invalidate_desktop();
        self.increment_cursor_count();
        Ok(())
    }

    /// Acquire a client-area DC with the registered class's drawing policy.
    /// With no window, use a common DC for the entire screen.
    /// After geometry-only operations, refresh outstanding DCs before drawing.
    pub fn get_dc(
        &mut self,
        window: Option<WindowHandle>,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<DcHandle, Error> {
        if let Some(window) = window {
            let node = self.window(window)?;
            if node.paint_session.is_some() {
                return Err(dcpu32_gdi::Error::InUse.into());
            }
            if let Ok(class) = self.metadata_class(window) {
                let owner = match self.class_dc_style(class) {
                    ClassDcStyle::Common => None,
                    ClassDcStyle::Own if node.has_own_dc => Some(PersistentOwner::Window(window)),
                    ClassDcStyle::Class if self.class_words(class).is_ok_and(|entry| entry.has_class_dc) =>
                    {
                        Some(PersistentOwner::Class(class))
                    }
                    _ => return Err(dcpu32_gdi::Error::InvalidHandle.into()),
                };
                if let Some(owner) = owner {
                    return self.acquire_persistent_dc(owner, window, gdi, display);
                }
            }
        }
        self.acquire_display_dc(window, false, gdi, display)
    }

    /// Acquire a common DC with its origin at the outer window corner.
    /// The visible portion of the menu bar is included.
    pub fn get_window_dc(
        &mut self,
        window: WindowHandle,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<DcHandle, Error> {
        self.acquire_display_dc(Some(window), true, gdi, display)
    }

    /// Release an acquired DC. Common DCs discard their drawing state.
    /// Common DCs are identified by HDC alone. A persistent native lease
    /// stays associated with the window that acquired it.
    pub fn release_dc(
        &mut self,
        window: Option<WindowHandle>,
        dc: DcHandle,
        gdi: &mut Gdi<'_>,
    ) -> Result<bool, Error> {
        if let Some(lease) = self.persistent_dcs.iter().flatten().find(|lease| lease.dc == dc) {
            if Some(lease.window) != window {
                return Ok(false);
            }
            return self.release_drawing_dc(window, dc, lease.retired_paint, gdi);
        }
        self.release_dc_by_handle(dc, gdi)
    }

    /// Release a common display DC by its handle (OEM USER ordinal 360).
    pub fn release_dc_by_handle(
        &mut self,
        dc: DcHandle,
        gdi: &mut Gdi<'_>,
    ) -> Result<bool, Error> {
        let Some(lease) = self.display_dcs.iter().flatten().find(|lease| lease.active && lease.dc == dc) else {
            return Ok(false);
        };
        self.release_drawing_dc(lease.window, dc, lease.retired_paint, gdi)
    }

    fn release_drawing_dc(
        &mut self,
        window: Option<WindowHandle>,
        dc: DcHandle,
        retired_paint: Option<u32>,
        gdi: &mut Gdi<'_>,
    ) -> Result<bool, Error> {
        if retired_paint.is_some() || window.and_then(|owner| self.window(owner).ok())
            .is_some_and(|node| node.paint_session.is_some_and(|active| active.dc == dc))
        {
            return Err(dcpu32_gdi::Error::InUse.into());
        }
        self.release_dc_lease(window, dc, gdi)
    }

    pub(crate) fn release_dc_lease(
        &mut self,
        window: Option<WindowHandle>,
        dc: DcHandle,
        gdi: &mut Gdi<'_>,
    ) -> Result<bool, Error> {
        if let Some(slot) = self.persistent_dcs.iter_mut().find(|slot| {
            slot.is_some_and(|stored| stored.dc == dc && Some(stored.window) == window)
        }) {
            if gdi.dc_origin(dc).is_err() {
                *slot = None;
                return Ok(false);
            }
            let stored = slot.as_mut().unwrap();
            if stored.acquisitions == 0 {
                return Ok(false);
            }
            stored.acquisitions -= 1;
            return Ok(true);
        }
        let Some(slot) = self
            .display_dcs
            .iter_mut()
            .find(|slot| slot.is_some_and(|lease| lease.active && lease.window == window && lease.dc == dc))
        else {
            return Ok(false);
        };
        match gdi.cache_display_view(dc) {
            Ok(()) => {
                slot.as_mut().unwrap().active = false;
                Ok(true)
            }
            Err(dcpu32_gdi::Error::InvalidHandle) => {
                *slot = None;
                Ok(false)
            }
            Err(error) => Err(error.into()),
        }
    }

    pub(crate) fn get_update_erase_dc(
        &mut self,
        window: WindowHandle,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<DcHandle, Error> {
        if self.window(window)?.paint_session.is_some() {
            return self.acquire_display_dc(Some(window), false, gdi, display);
        }
        self.get_dc(Some(window), gdi, display)
    }

    pub(crate) fn release_update_erase_dc(
        &mut self,
        window: WindowHandle,
        dc: DcHandle,
        gdi: &mut Gdi<'_>,
    ) -> Result<(), Error> {
        if !self.is_window(window) {
            if let Some(slot) = self.persistent_dcs.iter_mut().find(|slot| {
                slot.is_some_and(|stored| stored.window == window && stored.dc == dc)
            }) {
                return release_dead_persistent(slot, gdi);
            }
            return self.release_dc_lease(Some(window), dc, gdi).map(|_| ());
        }
        let restore = self.restore_paint_visibility(window, dc, gdi);
        let release = self.release_dc_lease(Some(window), dc, gdi);
        restore.and(release.map(|_| ()))
    }

    pub(crate) fn retire_paint(&mut self, window: WindowHandle, dc: DcHandle, serial: u32) {
        if let Some(lease) = self
            .display_dcs
            .iter_mut()
            .flatten()
            .find(|lease| lease.window == Some(window) && lease.dc == dc)
        {
            lease.retired_paint = Some(serial);
        } else if let Some(lease) = self
            .persistent_dcs
            .iter_mut()
            .flatten()
            .find(|lease| lease.window == window && lease.dc == dc)
        {
            lease.retired_paint = Some(serial);
        }
    }

    pub(crate) fn end_retired_paint(
        &mut self,
        window: WindowHandle,
        dc: DcHandle,
        serial: u32,
        gdi: &mut Gdi<'_>,
    ) -> Result<(), Error> {
        if let Some(slot) = self.display_dcs.iter_mut().find(|slot| {
            slot.is_some_and(|lease| {
                lease.window == Some(window)
                    && lease.dc == dc
                    && lease.retired_paint == Some(serial)
            })
        }) {
            delete_view(gdi, dc)?;
            *slot = None;
            return Ok(());
        }
        if let Some(slot) = self.persistent_dcs.iter_mut().find(|slot| {
            slot.is_some_and(|lease| {
                lease.window == window && lease.dc == dc && lease.retired_paint == Some(serial)
            })
        }) {
            return release_dead_persistent(slot, gdi);
        }
        Err(Error::InvalidParameter)
    }

    #[inline(never)]
    pub(crate) fn restore_paint_visibility(
        &self,
        window: WindowHandle,
        dc: DcHandle,
        gdi: &mut Gdi<'_>,
    ) -> Result<(), Error> {
        if self
            .persistent_dcs
            .iter()
            .flatten()
            .any(|stored| stored.dc == dc)
        {
            let (offset, visible) = self.display_clip(Some(window), false)?;
            gdi.bind_display_view(dc, offset, &visible, false)?;
        }
        Ok(())
    }

    /// Release this USER instance's contexts before closing the display.
    pub fn release_display_dcs(
        &mut self,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<(), Error> {
        for slot in &mut self.display_dcs {
            if let Some(lease) = slot.filter(|lease| lease.display == display) {
                if lease.active {
                    delete_view(gdi, lease.dc)?;
                }
                *slot = None;
            }
        }
        for slot in &mut self.persistent_dcs {
            if let Some(stored) = slot.filter(|stored| stored.display == display) {
                delete_view(gdi, stored.dc)?;
                *slot = None;
            }
        }
        Ok(())
    }

    /// Forget idle common-DC bindings for a window and its descendants, or for all windows.
    pub fn invalidate_cached_dcs(&mut self, root: Option<WindowHandle>) {
        for (index, slot) in self.display_dcs.into_iter().enumerate() {
            let Some(mut lease) = slot else { continue };
            if lease.active || root.is_some_and(|root| {
                !lease.window.is_some_and(|owner| owner == root || self.is_descendant(root, owner))
            }) {
                continue;
            }
            lease.window = None;
            lease.whole_window = true;
            self.display_dcs[index] = Some(lease);
        }
    }

    /// Recompute all active common DCs and persistent DCs assigned to this subtree.
    /// A missing root selects the entire display.
    pub fn refresh_display_dcs(
        &self,
        root: Option<WindowHandle>,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<(), Error> {
        if let Some(window) = root {
            self.window(window)?;
        }
        let common = self.display_dcs.iter().flatten()
            .filter(|v| v.display == display && v.active && v.retired_paint.is_none())
            .map(|v| (v.dc, v.window, v.whole_window));
        let persistent = self.persistent_dcs.iter().flatten()
            .filter(|v| v.display == display && v.retired_paint.is_none()
                && root.is_none_or(|root| root == v.window || self.is_descendant(root, v.window)))
            .map(|v| (v.dc, Some(v.window), false));
        let mut failure = None;
        for (dc, window, whole) in common.chain(persistent) {
            if window.is_some_and(|w| !self.is_window(w)) {
                if let Err(error) = gdi.detach_display_view(dc) {
                    failure.get_or_insert(error.into());
                }
                continue;
            }
            if let Err(error) = self.refresh_display_view(gdi, dc, window, whole) {
                let _ = gdi.detach_display_view(dc);
                failure.get_or_insert(error);
            }
        }
        failure.map_or(Ok(()), Err)
    }

    #[inline(never)]
    fn refresh_display_view(
        &self,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        window: Option<WindowHandle>,
        whole: bool,
    ) -> Result<(), Error> {
        let (offset, mut visible) = self.display_clip(window, whole)?;
        if let Some(window) = window {
            if let Some(paint) = self.window(window)?.paint_session.as_ref().filter(|p| p.dc == dc) {
                visible = crate::paint::intersect_damage(&visible, &paint.update, offset)?;
            }
        }
        Ok(gdi.bind_display_view(dc, offset, &visible, false)?)
    }

    fn reap_display_dcs(&mut self, gdi: &mut Gdi<'_>) -> Result<(), Error> {
        for (index, lease) in self.display_dcs.into_iter().enumerate() {
            if let Some(lease) = lease {
                if lease.window.is_some_and(|window| !self.is_window(window))
                    && (!lease.active || reap_view(gdi, lease.dc)?)
                {
                    self.display_dcs[index] = None;
                }
            }
        }
        for (index, stored) in self.persistent_dcs.into_iter().enumerate() {
            if let Some(stored) = stored {
                if !self.is_window(stored.window)
                    && (matches!(stored.owner, PersistentOwner::Window(_))
                        || stored.acquisitions != 0)
                {
                    match release_dead_persistent(&mut self.persistent_dcs[index], gdi) {
                        Ok(()) | Err(Error::Graphics(dcpu32_gdi::Error::InUse)) => {}
                        Err(error) => return Err(error),
                    }
                }
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn acquire_display_dc(
        &mut self,
        window: Option<WindowHandle>,
        whole_window: bool,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<DcHandle, Error> {
        self.reap_display_dcs(gdi)?;
        // The OEM moves each chosen entry to the front. Prefer a matching
        // binding, then an unused/screen entry, then the least recent idle one.
        let slots = &self.display_dcs;
        let matching = slots.iter().position(|slot| slot.is_some_and(|lease| {
            !lease.active && lease.display == display
                && lease.window == window && lease.whole_window == whole_window
        }));
        let index = matching.or_else(|| {
            slots.iter().rposition(|slot| slot.is_none_or(|lease| !lease.active && lease.window.is_none()))
        }).or_else(|| {
            slots.iter().rposition(|slot| slot.is_some_and(|lease| !lease.active))
        }).ok_or(Error::Capacity)?;
        let cached = slots[index].filter(|lease| lease.display == display).map(|lease| lease.dc);
        let (offset, visible) = self.display_clip(window, whole_window)?;
        let dc = create_window_view(gdi, display, offset, &visible, cached)?;
        self.display_dcs[..=index].rotate_right(1);
        self.display_dcs[0] = Some(DisplayDc {
            window, display, dc, whole_window, active: true, retired_paint: None,
        });
        Ok(dc)
    }

    #[inline(never)]
    fn acquire_persistent_dc(
        &mut self,
        owner: PersistentOwner,
        window: WindowHandle,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<DcHandle, Error> {
        self.reap_display_dcs(gdi)?;
        let index = self
            .persistent_dcs
            .iter()
            .position(|slot| slot.is_some_and(|stored| stored.owner == owner))
            .or_else(|| self.persistent_dcs.iter().position(Option::is_none))
            .ok_or(Error::Capacity)?;
        let stored = self.persistent_dcs[index].filter(|stored| gdi.dc_origin(stored.dc).is_ok());
        if let Some(stored) = stored {
            if stored.display != display {
                return Err(Error::InvalidParameter);
            }
            if stored.window != window && stored.acquisitions != 0 {
                return Err(dcpu32_gdi::Error::InUse.into());
            }
        }
        let (offset, visible) = self.display_clip(Some(window), false)?;
        let (dc, acquisitions) = if let Some(stored) = stored {
            let acquisitions = stored.acquisitions.checked_add(1).ok_or(Error::Capacity)?;
            gdi.bind_display_view(stored.dc, offset, &visible, stored.window != window)?;
            (stored.dc, acquisitions)
        } else {
            (create_window_view(gdi, display, offset, &visible, None)?, 1)
        };
        self.persistent_dcs[index] = Some(PersistentDc {
            owner,
            window,
            display,
            dc,
            acquisitions,
            retired_paint: None,
        });
        Ok(dc)
    }

    #[inline(never)]
    fn display_clip(
        &self,
        window: Option<WindowHandle>,
        whole_window: bool,
    ) -> Result<(Point, Region), Error> {
        if let Some(window) = window {
            if self.window(window)?.destroying {
                return Err(Error::InvalidWindow);
            }
            let bounds = if whole_window {
                self.get_window_rect(window)?
            } else {
                self.client_screen_rect(window)?
            };
            Ok((origin(bounds), self.visible_window_region(window, bounds)?))
        } else {
            Ok((
                Point::default(),
                Region::rectangle(self.get_client_rect(WindowHandle::DESKTOP)?),
            ))
        }
    }
}

fn release_dead_persistent(
    slot: &mut Option<PersistentDc>,
    gdi: &mut Gdi<'_>,
) -> Result<(), Error> {
    let stored = slot.as_mut().unwrap();
    match stored.owner {
        PersistentOwner::Window(_) => {
            delete_view(gdi, stored.dc)?;
            *slot = None;
        }
        PersistentOwner::Class(_) => match gdi.detach_display_view(stored.dc) {
            Ok(()) => {
                stored.acquisitions = 0;
                stored.retired_paint = None;
            }
            Err(dcpu32_gdi::Error::InvalidHandle) => *slot = None,
            Err(error) => return Err(error.into()),
        },
    }
    Ok(())
}

#[inline(never)]
fn create_window_view(
    gdi: &mut Gdi<'_>,
    display: DcHandle,
    offset: Point,
    visible: &Region,
    preferred: Option<DcHandle>,
) -> Result<DcHandle, Error> {
    let dc = gdi.acquire_display_view(display, preferred)?;
    if let Err(error) = gdi.bind_display_view(dc, offset, visible, false) {
        if preferred == Some(dc) {
            gdi.cache_display_view(dc)?;
        } else {
            gdi.delete_dc(dc)?;
        }
        return Err(error.into());
    }
    Ok(dc)
}

fn delete_view(gdi: &mut Gdi<'_>, dc: DcHandle) -> Result<bool, Error> {
    match gdi.delete_dc(dc) {
        Ok(()) => Ok(true),
        Err(dcpu32_gdi::Error::InvalidHandle) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn reap_view(gdi: &mut Gdi<'_>, dc: DcHandle) -> Result<bool, Error> {
    match delete_view(gdi, dc) {
        Ok(_) => Ok(true),
        Err(Error::Graphics(dcpu32_gdi::Error::InUse)) => Ok(false),
        Err(error) => Err(error),
    }
}
