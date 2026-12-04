use crate::{Error, Rect, User, WindowHandle, WM_NCCALCSIZE};

pub(crate) struct NonClientCalcRequest {
    window: WindowHandle,
    outer: Rect,
    default: Rect,
    reply: Option<Rect>,
}

impl User {
    /// Read the current WM_NCCALCSIZE rectangle in screen coordinates.
    pub fn non_client_calc_rect(&self, window: WindowHandle) -> Result<Rect, Error> {
        let request = self.non_client_calc_request.as_ref()
            .filter(|request| request.window == window)
            .ok_or(Error::InvalidParameter)?;
        Ok(request.reply.unwrap_or(request.outer))
    }

    /// Replace the current WM_NCCALCSIZE rectangle with the client bounds.
    pub fn set_non_client_calc_rect(&mut self, window: WindowHandle, rect: Rect) -> Result<(), Error> {
        let request = self.non_client_calc_request.as_mut()
            .filter(|request| request.window == window)
            .ok_or(Error::InvalidParameter)?;
        let outer = request.outer;
        if rect.left < outer.left || rect.top < outer.top || rect.right > outer.right
            || rect.bottom > outer.bottom || rect.left > rect.right || rect.top > rect.bottom
        {
            return Err(Error::InvalidParameter);
        }
        request.reply = Some(rect);
        Ok(())
    }

    pub(crate) fn request_default_non_client_calc(&mut self, window: WindowHandle) {
        if let Some(request) = self.non_client_calc_request.as_mut().filter(|request| request.window == window) {
            request.reply = Some(request.default);
        }
    }

    pub(crate) fn check_client_calculation(&self, window: WindowHandle) -> Result<(), Error> {
        if self.window(window)?.calculating_client {
            Err(dcpu32_gdi::Error::InUse.into())
        } else {
            Ok(())
        }
    }

    pub(crate) fn check_client_layout_change(&self, window: WindowHandle) -> Result<(), Error> {
        self.check_client_calculation(window)?;
        let node = self.window(window)?;
        if self.preparing_client_layout && node.parent == WindowHandle::DESKTOP && !node.popup {
            return Err(dcpu32_gdi::Error::InUse.into());
        }
        Ok(())
    }

    pub(crate) fn with_client_layout_preparation<T>(
        &mut self,
        prepare: impl FnOnce(&mut Self) -> Result<T, Error>,
    ) -> Result<T, Error> {
        if self.preparing_client_layout {
            return Err(dcpu32_gdi::Error::InUse.into());
        }
        self.preparing_client_layout = true;
        let result = prepare(self);
        self.preparing_client_layout = false;
        result
    }

    pub(crate) fn prepare_display_client(
        &mut self,
        window: WindowHandle,
        bounds: Rect,
    ) -> Result<Option<Rect>, Error> {
        crate::windows::check_rect(bounds)?;
        self.with_client_layout_preparation(|user| {
            let client = user.request_display_client_override(window, bounds)?;
            user.validate_prepared_client(window, bounds, client)?;
            Ok(client)
        })
    }

    pub(crate) fn calculate_non_client(&mut self, window: WindowHandle) -> Result<bool, Error> {
        self.check_client_calculation(window)?;
        let node = self.window(window)?;
        if node.class.is_none() || node.icon_rect.is_some() {
            self.validate_child_geometry(window)?;
            return Ok(false);
        }
        let outer = self.get_window_rect(window)?;
        let previous_client = node.client_override;
        let client = self.request_client_override(window, outer)?;
        if self.get_window_rect(window)? != outer {
            // A nested topology change published different geometry during the callback.
            return Ok(false);
        }
        self.window_mut(window)?.client_override = client;
        if let Err(error) = self.validate_child_geometry(window) {
            self.window_mut(window)?.client_override = previous_client;
            return Err(error);
        }
        Ok(client != previous_client)
    }

    pub(crate) fn request_client_override(&mut self, window: WindowHandle, outer: Rect) -> Result<Option<Rect>, Error> {
        let default = self.window(window)?.default_client_bounds_at(outer, &self.menus);
        self.request_client_override_with_default(window, outer, default)
    }

    pub(crate) fn request_display_client_override(
        &mut self, window: WindowHandle, outer: Rect,
    ) -> Result<Option<Rect>, Error> {
        let default = self.window(window)?.default_display_client_bounds_at(outer, &self.menus);
        self.request_client_override_with_default(window, outer, default)
    }

    pub(crate) fn request_client_override_with_default(
        &mut self,
        window: WindowHandle,
        outer: Rect,
        default: Rect,
    ) -> Result<Option<Rect>, Error> {
        self.check_client_calculation(window)?;
        self.window_mut(window)?.calculating_client = true;
        let previous_request = self.non_client_calc_request.replace(NonClientCalcRequest {
            window, outer, default, reply: None,
        });
        let dispatch = self.send_message(window, WM_NCCALCSIZE, 0, 0);
        let request = core::mem::replace(&mut self.non_client_calc_request, previous_request).unwrap();
        self.window_mut(window)?.calculating_client = false;
        dispatch?;
        Ok(request.reply.filter(|&rect| rect != default).map(|rect| Rect::new(
            rect.left - outer.left, rect.top - outer.top, rect.right - outer.left, rect.bottom - outer.top,
        )))
    }
}
