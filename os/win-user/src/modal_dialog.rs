use crate::{
    load_dialog_template,
    messages::is_input,
    resources::{ResourceId, Resources},
    DialogSpec, Error, Message, MessageFilter, User, WindowHandle, WM_PAINT, WM_QUIT,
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
    /// Return the current system-modal window on this USER desktop.
    pub fn get_sys_modal_window(&self) -> Option<WindowHandle> {
        self.system_modal
    }

    /// Restrict input to this window and its dependents until modality is
    /// cleared or transferred by activation. Return the previous window.
    pub fn set_sys_modal_window(
        &mut self,
        window: Option<WindowHandle>,
    ) -> Result<Option<WindowHandle>, Error> {
        if let Some(window) = window {
            self.check_application_window(window)?;
            if self.window(window)?.destroying {
                return Err(Error::InvalidWindow);
            }
        }
        let before = core::mem::replace(&mut self.system_modal, window);
        if before != window {
            self.discard_input_outside_system_modal();
            self.release_unavailable_input();
        }
        Ok(before)
    }

    pub(crate) fn system_modal_allows(&self, mut window: WindowHandle) -> bool {
        let Some(modal) = self.system_modal else {
            return true;
        };
        if let Some(popup) = self.menu_popup.filter(|popup| popup.window == window) {
            window = popup.owner;
        }
        while window != WindowHandle::DESKTOP {
            if window == modal {
                return true;
            }
            let Ok(node) = self.window(window) else {
                break;
            };
            window = node.owner.unwrap_or(node.parent);
        }
        false
    }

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
        self.run_modal(
            spec.owner,
            false,
            |user| user.build_dialog(resources, template, spec),
            &mut wait,
            &mut dispatch,
        )
    }

    pub(crate) fn run_modal<E>(
        &mut self,
        owner: Option<WindowHandle>,
        system_modal: bool,
        build: impl FnOnce(&mut Self) -> Result<WindowHandle, Error>,
        wait: &mut impl FnMut(&mut Self) -> Result<bool, E>,
        dispatch: &mut impl FnMut(&mut Self, Message) -> Result<(), E>,
    ) -> Result<Option<i32>, DialogBoxError<E>> {
        let slot = self
            .modals
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Capacity)?;
        let saved_focus = self.get_focus();
        let saved_active = self.get_active_window();
        let saved_system_modal = self.get_sys_modal_window();
        let restrict_input = system_modal || saved_system_modal.is_some();
        let owner_was_enabled = owner
            .map(|owner| self.window(owner).map(|node| node.enabled))
            .transpose()?;
        let dialog = build(self)?;
        self.modals[slot] = Some(Modal {
            window: dialog,
            result: None,
        });

        let result = (|| {
            if !self.is_window_enabled(dialog) {
                return Err(Error::InvalidParameter.into());
            }
            if restrict_input {
                self.set_sys_modal_window(Some(dialog))?;
            }
            self.release_capture();
            if let Some(owner) = owner.filter(|_| owner_was_enabled == Some(true)) {
                self.enable_window(owner, false)?;
            }
            if self.modal_result(dialog).is_none() {
                self.initialize_dialog(dialog, true)?;
            }
            self.run_modal_loop(slot, wait, dispatch)
        })();

        self.modals[slot] = None;
        let destroyed = if self.is_window(dialog) {
            self.destroy_window(dialog)
        } else {
            Ok(())
        };
        if restrict_input {
            self.set_sys_modal_window(
                saved_system_modal
                    .filter(|&window| self.window(window).is_ok_and(|node| !node.destroying)),
            )?;
        }
        let restored = if let Some(owner) = owner.filter(|&owner| self.is_window(owner)) {
            self.enable_window(owner, owner_was_enabled.unwrap())
                .map(|_| ())
        } else {
            Ok(())
        };
        if let Some(active) = saved_active
            .filter(|&window| self.is_window_enabled(window) && self.is_window_visible(window))
        {
            self.activate_window(Some(active), !restrict_input)?;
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
                self.quit = Some(message);
                self.new_message = true;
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
