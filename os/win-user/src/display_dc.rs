use dcpu32_gdi::{DcHandle, Gdi, Region};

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
    /// Acquire a client-area DC with the registered class's drawing policy.
    /// With no window, use a common DC for the entire screen.
    /// Release the DC before changing window geometry or z-order.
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
            if let Some(class) = node.class {
                let owner = match self.class_dc_style(class) {
                    ClassDcStyle::Common => None,
                    ClassDcStyle::Own => Some(PersistentOwner::Window(window)),
                    ClassDcStyle::Class => Some(PersistentOwner::Class(class)),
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
    /// Returns false for a mismatched window or an inactive acquisition.
    pub fn release_dc(
        &mut self,
        window: Option<WindowHandle>,
        dc: DcHandle,
        gdi: &mut Gdi<'_>,
    ) -> Result<bool, Error> {
        if window
            .and_then(|window| self.window(window).ok())
            .is_some_and(|node| node.paint_session.is_some_and(|active| active.dc == dc))
            || self.display_dcs.iter().flatten().any(|lease| {
                lease.window == window && lease.dc == dc && lease.retired_paint.is_some()
            })
            || self.persistent_dcs.iter().flatten().any(|lease| {
                Some(lease.window) == window && lease.dc == dc && lease.retired_paint.is_some()
            })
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
            .find(|slot| slot.is_some_and(|lease| lease.window == window && lease.dc == dc))
        else {
            return Ok(false);
        };
        let released = delete_view(gdi, dc)?;
        *slot = None;
        Ok(released)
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
                delete_view(gdi, lease.dc)?;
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

    fn reap_display_dcs(&mut self, gdi: &mut Gdi<'_>) -> Result<(), Error> {
        for (index, lease) in self.display_dcs.into_iter().enumerate() {
            if let Some(lease) = lease {
                if lease.window.is_some_and(|window| !self.is_window(window))
                    && reap_view(gdi, lease.dc)?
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
        let index = self
            .display_dcs
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Capacity)?;
        let (offset, visible) = self.display_clip(window, whole_window)?;
        let dc = create_window_view(gdi, display, offset, &visible)?;
        self.display_dcs[index] = Some(DisplayDc {
            window,
            display,
            dc,
            retired_paint: None,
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
            (create_window_view(gdi, display, offset, &visible)?, 1)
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
) -> Result<DcHandle, Error> {
    let dc = gdi.create_display_view(display)?;
    if let Err(error) = gdi.bind_display_view(dc, offset, visible, false) {
        gdi.delete_dc(dc)?;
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
