use crate::{
    load_dialog_template,
    resources::{ResourceId, Resources},
    DialogSpec, Error, Message, MessageFilter, User, WindowHandle, WM_KEYDOWN, WM_MOUSEMOVE,
    WM_PAINT, WM_QUIT,
};

#[derive(Debug, Eq, PartialEq)]
pub enum DialogBoxError<E> {
    Window(Error),
    Adapter(E),
}

impl<E> From<Error> for DialogBoxError<E> {
    fn from(error: Error) -> Self {
        Self::Window(error)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Modal {
    window: WindowHandle,
    result: Option<i32>,
}

impl User {
    /// Run a modal dialog in this USER instance. The input adapter waits
    /// when the queue is empty. The application dispatcher paints windows
    /// and handles queued messages outside the dialog.
    pub fn dialog_box<E>(
        &mut self,
        resources: &Resources<'_>,
        resource: ResourceId<'_>,
        spec: DialogSpec,
        mut wait: impl FnMut(&mut Self) -> Result<bool, E>,
        mut dispatch: impl FnMut(&mut Self, Message) -> Result<(), E>,
    ) -> Result<Option<i32>, DialogBoxError<E>> {
        let template = load_dialog_template(resources, resource)
            .map_err(|_| Error::InvalidResource)?
            .ok_or(Error::InvalidResource)?;
        let slot = self
            .modals
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Capacity)?;
        let saved_focus = self.get_focus();
        let saved_active = self.get_active_window();
        let owner_was_enabled = spec
            .owner
            .map(|owner| self.window(owner).map(|node| node.enabled))
            .transpose()?;
        let dialog = self.build_dialog(resources, template, spec)?;
        self.modals[slot] = Some(Modal {
            window: dialog,
            result: None,
        });

        let result = (|| {
            if !self.is_window_enabled(dialog) {
                return Err(Error::InvalidParameter.into());
            }
            self.release_capture();
            if let Some(owner) = spec.owner.filter(|_| owner_was_enabled == Some(true)) {
                self.enable_window(owner, false)?;
            }
            if self.modal_result(dialog).is_none() {
                self.initialize_dialog(dialog, true)?;
            }
            self.run_modal_loop(slot, &mut wait, &mut dispatch)
        })();

        self.modals[slot] = None;
        let destroyed = if self.is_window(dialog) {
            self.destroy_window(dialog)
        } else {
            Ok(())
        };
        let restored = if let Some(owner) = spec.owner.filter(|&owner| self.is_window(owner)) {
            self.enable_window(owner, owner_was_enabled.unwrap())
                .map(|_| ())
        } else {
            Ok(())
        };
        if let Some(active) = saved_active
            .filter(|&window| self.is_window_enabled(window) && self.is_window_visible(window))
        {
            self.set_active_window(Some(active))?;
        }
        if let Some(focus) = saved_focus
            .filter(|&window| self.is_window_enabled(window) && self.is_window_visible(window))
        {
            self.set_focus(Some(focus))?;
        }
        let value = result?;
        destroyed?;
        restored?;
        Ok(value)
    }

    fn run_modal_loop<E>(
        &mut self,
        slot: usize,
        wait: &mut impl FnMut(&mut Self) -> Result<bool, E>,
        dispatch: &mut impl FnMut(&mut Self, Message) -> Result<(), E>,
    ) -> Result<Option<i32>, DialogBoxError<E>> {
        loop {
            let modal = self.modals[slot].unwrap();
            if modal.result.is_some() || !self.is_window(modal.window) {
                return Ok(modal.result);
            }
            let Some(message) = self.peek_message(MessageFilter::default(), true) else {
                if !wait(self).map_err(DialogBoxError::Adapter)? {
                    return Ok(self.modals[slot].unwrap().result);
                }
                continue;
            };
            if message.id == WM_QUIT {
                self.post_quit_message(message.wparam as i32);
                return Ok(None);
            }
            if message.id != WM_PAINT && self.is_dialog_message(modal.window, message)? {
                continue;
            }
            if is_input(message.id) {
                if let Some(popup) = self.menu_popup.filter(|popup| {
                    popup.owner == modal.window || self.is_child(modal.window, popup.owner)
                }) {
                    if message.window == Some(popup.window) {
                        self.dispatch_message(message)?;
                    }
                }
                continue;
            }
            dispatch(self, message).map_err(DialogBoxError::Adapter)?;
        }
    }

    /// Set the return value. Destruction and owner restoration occur after
    /// the current dialog callback returns.
    pub fn end_dialog(&mut self, dialog: WindowHandle, result: i32) -> Result<(), Error> {
        self.window(dialog)?;
        let modal = self
            .modals
            .iter_mut()
            .flatten()
            .find(|modal| modal.window == dialog)
            .ok_or(Error::InvalidWindow)?;
        modal.result = Some(result);
        Ok(())
    }

    pub(crate) fn is_modal_dialog(&self, dialog: WindowHandle) -> bool {
        self.modals
            .iter()
            .flatten()
            .any(|modal| modal.window == dialog)
    }

    pub(crate) fn modal_result(&self, dialog: WindowHandle) -> Option<i32> {
        self.modals
            .iter()
            .flatten()
            .find(|modal| modal.window == dialog)?
            .result
    }
}

fn is_input(id: u32) -> bool {
    (WM_KEYDOWN..=0x0109).contains(&id) || (WM_MOUSEMOVE..=0x0209).contains(&id)
}
