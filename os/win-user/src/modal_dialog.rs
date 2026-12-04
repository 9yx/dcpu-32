use crate::{
    load_dialog_template,
    messages::is_input,
    resources::{ResourceId, Resources},
    windows::WS_VISIBLE,
    DialogSpec, Error, Message, MessageFilter, User, WindowHandle, MSGF_DIALOGBOX, MSGF_MESSAGEBOX,
    WM_PAINT, WM_QUIT, WM_SYSTIMER,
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
pub struct SessionDialogOwnerState {
    pub enabled: bool,
    pub active: bool,
    pub focus: Option<crate::SessionWindow>,
}

#[derive(Clone, Copy)]
pub struct SessionDialogOwner {
    pub window: crate::SessionWindow,
    pub client_origin: crate::Point,
    pub client_bounds: fn(&mut User, crate::SessionWindow) -> Result<crate::Rect, Error>,
    pub suspend: fn(&mut User, crate::SessionWindow) -> Result<SessionDialogOwnerState, Error>,
    pub restore_input: fn(&mut User, crate::SessionWindow, SessionDialogOwnerState) -> Result<(), Error>,
    /// Change the enabled state and return the previous enabled state.
    pub enable: fn(&mut User, crate::SessionWindow, bool) -> Result<bool, Error>,
}

impl SessionDialogOwner {
    fn restore_enabled(self, user: &mut User, enabled: bool) -> Result<(), Error> {
        match (self.enable)(user, self.window, enabled) {
            Ok(_) | Err(Error::InvalidWindow) => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn restore_input(self, user: &mut User, state: SessionDialogOwnerState) -> Result<(), Error> {
        match (self.restore_input)(user, self.window, state) {
            Ok(()) | Err(Error::InvalidWindow) => Ok(()),
            Err(error) => Err(error),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Modal {
    window: WindowHandle,
    session_owner: Option<(SessionDialogOwner, SessionDialogOwnerState)>,
    reparented_session_owner: Option<SessionDialogOwner>,
    session_modal: Option<crate::SessionWindow>,
    ending: bool,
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
        let before = self.system_modal;
        if let (Some(session), Some(anchor)) = (self.window_session, window.or(before)) {
            let identity = self.session_window(anchor)?;
            let update = if window.is_some() { crate::SystemModalUpdate::Set } else { crate::SystemModalUpdate::Clear };
            (session.update_system_modal)(identity, update)?;
        }
        self.apply_system_modal(window);
        Ok(before)
    }

    pub(crate) fn activate_system_modal(&mut self, window: WindowHandle) -> Result<(), Error> {
        if let Some(session) = self.window_session {
            let identity = self.session_window(window)?;
            let previous = (session.update_system_modal)(identity, crate::SystemModalUpdate::Activate)?;
            self.receive_session_system_modal(previous.map(|_| identity));
        } else if self.system_modal.is_some() {
            self.set_sys_modal_window(Some(window))?;
        }
        Ok(())
    }

    /// Apply the session's current modal identity without publishing it again.
    pub fn receive_session_system_modal(&mut self, modal: Option<crate::SessionWindow>) {
        let local = modal.and_then(|identity| self.session_handle(identity).ok());
        self.apply_system_modal(local);
        if modal.is_some() && local.is_none() {
            self.discard_session_input();
        }
    }

    fn apply_system_modal(&mut self, window: Option<WindowHandle>) {
        if self.system_modal != window {
            self.system_modal = window;
            self.discard_input_outside_system_modal();
            self.release_unavailable_input();
        }
    }

    pub(crate) fn system_modal_allows(&self, window: WindowHandle) -> bool {
        let Some(modal) = self.system_modal else {
            return true;
        };
        // The internal menu window acts on behalf of its owner while tracking.
        let window = self.menu_popup.filter(|popup| popup.window == window)
            .map_or(window, |popup| popup.owner);
        window == modal || self.is_child(modal, window)
    }

    /// Run a modal dialog in this USER instance. The input adapter waits
    /// when the queue is empty. The application dispatcher paints windows
    /// and handles queued messages outside the dialog.
    pub fn dialog_box<E>(
        &mut self,
        resources: &Resources<'_>,
        resource: ResourceId<'_>,
        spec: DialogSpec,
        wait: impl FnMut(&mut Self) -> Result<bool, E>,
        dispatch: impl FnMut(&mut Self, Message) -> Result<(), E>,
    ) -> Result<Option<i32>, DialogBoxError<E>> {
        self.dialog_box_impl(resources, resource, spec, None, wait, dispatch)
    }

    /// Run a top-level modal dialog whose owner belongs to the window session.
    pub fn dialog_box_with_session_owner<E>(
        &mut self,
        resources: &Resources<'_>,
        resource: ResourceId<'_>,
        spec: DialogSpec,
        owner: SessionDialogOwner,
        wait: impl FnMut(&mut Self) -> Result<bool, E>,
        dispatch: impl FnMut(&mut Self, Message) -> Result<(), E>,
    ) -> Result<Option<i32>, DialogBoxError<E>> {
        if spec.owner.is_some() {
            return Err(Error::InvalidParameter.into());
        }
        self.dialog_box_impl(resources, resource, spec, Some(owner), wait, dispatch)
    }

    fn dialog_box_impl<E>(
        &mut self,
        resources: &Resources<'_>,
        resource: ResourceId<'_>,
        spec: DialogSpec,
        session_owner: Option<SessionDialogOwner>,
        mut wait: impl FnMut(&mut Self) -> Result<bool, E>,
        mut dispatch: impl FnMut(&mut Self, Message) -> Result<(), E>,
    ) -> Result<Option<i32>, DialogBoxError<E>> {
        let template = load_dialog_template(resources, resource)
            .map_err(|_| Error::InvalidResource)?
            .ok_or(Error::InvalidResource)?;
        self.run_modal(
            spec.owner,
            session_owner,
            false,
            |user| {
                let dialog = user.build_dialog(resources, template, spec, session_owner)?;
                Ok((dialog, template.style & WS_VISIBLE != 0))
            },
            &mut wait,
            &mut dispatch,
        )
    }

    pub(crate) fn run_modal<E>(
        &mut self,
        owner: Option<WindowHandle>,
        session_owner: Option<SessionDialogOwner>,
        system_modal: bool,
        build: impl FnOnce(&mut Self) -> Result<(WindowHandle, bool), Error>,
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
        let mut restrict_input = system_modal || saved_system_modal.is_some();
        let mut previous_modal_was_foreign = false;
        let join_shared_modal = session_owner.is_some() && self.window_session.is_some();
        let mut owner_was_enabled = owner
            .map(|owner| self.window(owner).map(|node| node.enabled))
            .transpose()?;
        let mut created_dialog = None;
        let mut suspended_owner = None;
        let result = (|| {
            if let Some(owner) = owner.filter(|_| owner_was_enabled == Some(true)) {
                self.enable_window(owner, false)?;
                self.window(owner)?;
            }
            if let Some(owner) = session_owner {
                let state = (owner.suspend)(self, owner.window)?;
                owner_was_enabled = Some(state.enabled);
                suspended_owner = Some((owner, state));
            }
            let (dialog, initially_visible) = build(self)?;
            created_dialog = Some(dialog);
            self.modals[slot] = Some(Modal {
                window: dialog,
                session_owner: suspended_owner,
                reparented_session_owner: None,
                session_modal: None,
                ending: false,
                result: None,
            });
            // A child can run its dialog procedure while modality disables its parent.
            if !self.is_input_enabled(dialog)
                && !(self.window(dialog)?.is_child_window() && self.is_window_enabled(dialog))
            {
                return Err(Error::InvalidParameter.into());
            }
            if join_shared_modal {
                let session = self.window_session.unwrap();
                let identity = self.session_window(dialog)?;
                let previous = (session.update_system_modal)(identity, crate::SystemModalUpdate::EnterDialog)?;
                restrict_input = previous.is_some();
                previous_modal_was_foreign = previous.is_some_and(|window| window.process != identity.process);
                self.modals[slot].as_mut().unwrap().session_modal = previous.map(|_| identity);
                self.receive_session_system_modal(previous.map(|_| identity));
            } else if restrict_input {
                self.set_sys_modal_window(Some(dialog))?;
            }
            self.release_capture();
            if self.modal_result(dialog).is_none() {
                self.initialize_dialog(dialog, initially_visible)?;
            }
            self.run_modal_loop(slot, wait, dispatch)
        })();

        let restore_owner = owner_was_enabled == Some(true) || !matches!(&result, Ok(Some(_)));
        let restored = match owner_was_enabled.filter(|_| restore_owner) {
            Some(enabled) if session_owner.is_some() => session_owner.unwrap().restore_enabled(self, enabled),
            Some(enabled) => owner.filter(|&window| self.is_window(window))
                .map_or(Ok(()), |window| self.enable_window(window, enabled).map(|_| ())),
            None => Ok(()),
        };
        let restored_modal = self.restore_dialog_system_modal(slot);
        let unfinished_session_owner = self.modals[slot].and_then(|modal| modal.session_owner);
        self.modals[slot] = None;
        let destroyed = if let Some(dialog) = created_dialog.filter(|&dialog| self.is_window(dialog)) {
            self.destroy_window(dialog)
        } else {
            Ok(())
        };
        if restrict_input && !join_shared_modal {
            self.set_sys_modal_window(
                saved_system_modal
                    .filter(|&window| self.window(window).is_ok_and(|node| !node.destroying)),
            )?;
        }
        if !previous_modal_was_foreign && suspended_owner.is_none_or(|(_, state)| state.focus.is_none()) {
            if let Some(active) = saved_active
                .filter(|&window| self.is_input_enabled(window) && self.is_window_content_displayed(window))
            {
                self.activate_window(Some(active), !restrict_input)?;
            }
            if let Some(focus) = saved_focus
                .filter(|&window| self.check_focus_target(Some(window)).is_ok())
            {
                self.restore_focus(focus)?;
            }
        }
        let restored_input = match suspended_owner {
            Some((owner, state)) if !matches!(&result, Ok(Some(_))) => owner.restore_input(self, state),
            Some((owner, state)) if unfinished_session_owner.is_some() && state.enabled && restored.is_ok() => {
                owner.restore_input(self, SessionDialogOwnerState { enabled: true, active: false, focus: None })
            }
            _ => Ok(()),
        };
        let value = result?;
        destroyed?;
        restored?;
        restored_modal?;
        restored_input?;
        Ok(value)
    }

    fn run_modal_loop<E>(
        &mut self,
        slot: usize,
        wait: &mut impl FnMut(&mut Self) -> Result<bool, E>,
        dispatch: &mut impl FnMut(&mut Self, Message) -> Result<(), E>,
    ) -> Result<Option<i32>, DialogBoxError<E>> {
        let dialog = self.modals[slot].unwrap().window;
        let code = if self.window(dialog).is_ok_and(|window| window.message_box.is_some()) {
            MSGF_MESSAGEBOX
        } else {
            MSGF_DIALOGBOX
        };
        let mut show_pending = !self.is_window_visible(dialog);
        let mut show_after_timer = false;
        loop {
            let modal = self.modals[slot].unwrap();
            if modal.result.is_some() || !self.is_window(modal.window) {
                return Ok(modal.result);
            }
            let next = if show_pending && show_after_timer {
                None
            } else {
                self.peek_message(MessageFilter::default(), true)
            };
            let Some(mut message) = next else {
                if show_pending {
                    show_pending = false;
                    self.present_initialized_dialog(dialog, true)?;
                    continue;
                }
                let _ = self.sync_session_top_level();
                if !wait(self).map_err(DialogBoxError::Adapter)? {
                    return Ok(self.modals[slot].unwrap().result);
                }
                continue;
            };
            show_after_timer = message.id == WM_SYSTIMER;
            if message.id != WM_QUIT && !self.popup_receives_input(&message)
                && (self.call_msg_filter(&mut message, code)
                    || self.modal_result(modal.window).is_some() || !self.is_window(modal.window))
            {
                continue;
            }
            if message.id == WM_QUIT {
                self.quit = Some(crate::messages::PendingQuit { message, observed: true });
                self.new_message = true;
                return Ok(None);
            }
            if message.id != WM_PAINT && self.is_dialog_message(modal.window, message)? {
                continue;
            }
            if is_input(message.id) {
                if self.menu_popup.is_some_and(|popup| {
                    message.window == Some(popup.window)
                        && (popup.owner == modal.window || self.is_child(modal.window, popup.owner))
                }) {
                    self.dispatch_message(message)?;
                    continue;
                }
                if !message.window.is_some_and(|window| {
                    self.is_input_enabled(window)
                        && self.is_window_displayed(window)
                        && self.system_modal_allows(window)
                }) {
                    continue;
                }
                self.translate_queued_key(&message);
            }
            dispatch(self, message).map_err(DialogBoxError::Adapter)?;
        }
    }

    pub(crate) fn has_dialog_session_modal(&self, dialog: WindowHandle) -> bool {
        self.modals.iter().flatten().any(|modal| modal.window == dialog && modal.session_modal.is_some())
    }

    pub(crate) fn clear_dialog_session_modal(&mut self, dialog: WindowHandle) {
        if let Some(modal) = self.modals.iter_mut().flatten().find(|modal| modal.window == dialog) {
            modal.session_modal = None;
        }
    }

    fn restore_dialog_system_modal(&mut self, slot: usize) -> Result<(), Error> {
        if let Some(dialog) = self.modals[slot].and_then(|modal| modal.session_modal) {
            let session = self.window_session.ok_or(Error::Unsupported)?;
            let current = (session.update_system_modal)(dialog, crate::SystemModalUpdate::LeaveDialog)?;
            self.modals[slot].as_mut().unwrap().session_modal = None;
            self.receive_session_system_modal(current);
        }
        Ok(())
    }

    /// Hide the dialog and reactivate its owner. Destruction stays deferred
    /// until the current dialog callback returns.
    pub fn end_dialog(&mut self, dialog: WindowHandle, result: i32) -> Result<(), Error> {
        let window = self.window(dialog)?;
        let foreign_owner = window.session_parent.map(|parent| parent.window).or(window.session_popup_owner);
        let owner = self.get_parent(dialog)?;
        let slot = self
            .modals
            .iter()
            .position(|modal| modal.is_some_and(|modal| modal.window == dialog))
            .ok_or(Error::InvalidWindow)?;
        let modal = self.modals[slot].as_mut().unwrap();
        if modal.ending {
            return Ok(());
        }
        if modal.result.is_some() {
            modal.result = Some(result);
            return Ok(());
        }
        modal.ending = true;
        // EndDialog uses the current relationship. The outer loop restores the owner it suspended.
        let session_owner = modal.session_owner.filter(|(owner, _)| Some(owner.window) == foreign_owner)
            .or_else(|| {
                let owner = modal.reparented_session_owner.filter(|owner| Some(owner.window) == foreign_owner)?;
                // This invocation holds no recovery reservation for the replacement owner.
                Some((owner, SessionDialogOwnerState { enabled: false, active: true, focus: None }))
            });
        let finished = (|| {
            if let Some((owner, _)) = session_owner {
                owner.restore_enabled(self, true)?;
            }
            if let Some(owner) = owner.filter(|&owner| self.window(owner).is_ok_and(|node| !node.destroying)) {
                self.enable_window(owner, true)?;
            }
            if self.window(dialog).is_ok_and(|node| node.visible && !node.destroying) {
                self.show_window(dialog, false)?;
            }
            if let Some(owner) = owner.filter(|&owner| self.is_input_enabled(owner) && self.is_window_content_displayed(owner)) {
                if !self.window(owner)?.is_child_window() {
                    self.activate_window(Some(owner), false)?;
                }
            }
            self.restore_dialog_system_modal(slot)?;
            if let Some((owner, mut state)) = session_owner {
                state.active = true;
                owner.restore_input(self, state)?;
                let modal = self.modals[slot].as_mut().unwrap();
                if modal.session_owner.is_some_and(|(original, _)| original.window == owner.window) {
                    modal.session_owner = None;
                }
            }
            Ok(())
        })();
        let modal = self.modals[slot].as_mut().unwrap();
        modal.ending = false;
        modal.result = Some(result);
        finished
    }

    pub(crate) fn update_modal_parent_adapter(&mut self, dialog: WindowHandle, owner: Option<SessionDialogOwner>) {
        if let Some(modal) = self.modals.iter_mut().flatten().find(|modal| modal.window == dialog) {
            modal.reparented_session_owner = owner;
        }
    }

    /// Snapshot the owner's input state in its own USER instance.
    pub fn dialog_owner_input_state(
        &self,
        owner: WindowHandle,
        session_focus: Option<crate::SessionWindow>,
    ) -> Result<SessionDialogOwnerState, Error> {
        self.check_application_window(owner)?;
        let focus = session_focus.filter(|identity| self.session_handle(*identity).is_ok_and(|focus| {
            self.get_focus() == Some(focus) && (focus == owner || self.is_child(owner, focus))
        }));
        let active = self.get_active_window() == Some(owner);
        let enabled = self.is_window_enabled(owner);
        Ok(SessionDialogOwnerState { enabled, active, focus })
    }

    /// Restore eligible activation and keyboard focus in the owner's USER instance.
    pub fn restore_dialog_owner_input(
        &mut self,
        owner: WindowHandle,
        activate: bool,
        focus: Option<crate::SessionWindow>,
    ) -> Result<(), Error> {
        self.window(owner)?;
        if activate && !self.window(owner)?.is_child_window()
            && self.is_input_enabled(owner) && self.is_window_content_displayed(owner)
        {
            self.activate_window(Some(owner), false)?;
        }
        if let Some(focus) = focus.and_then(|identity| self.session_handle(identity).ok())
            .filter(|&focus| (focus == owner || self.is_child(owner, focus))
                && self.check_focus_target(Some(focus)).is_ok())
        {
            self.restore_focus(focus)?;
        }
        Ok(())
    }

    /// Return the foreign child surface of the dialog opened for this owner.
    /// The invocation keeps its identity while the drawable bounds follow its current parent.
    pub fn foreign_dialog_surface(
        &self, owner: crate::SessionWindow,
    ) -> Result<Option<(WindowHandle, crate::Rect)>, Error> {
        let Some(modal) = self.modals.iter().rev().flatten().find(|modal| {
            modal.result.is_none()
                && modal.session_owner.is_some_and(|(original, _)| original.window == owner)
                && self.is_window(modal.window)
        }) else { return Ok(None) };
        Ok(self.foreign_child_bounds(modal.window)?.map(|bounds| (modal.window, bounds)))
    }

    pub(crate) fn is_modal_dialog(&self, dialog: WindowHandle) -> bool {
        self.modals
            .iter()
            .flatten()
            .any(|modal| modal.window == dialog)
    }

    pub(crate) fn modal_accepts_input(&self, dialog: WindowHandle) -> bool {
        self.modals.iter().flatten().any(|modal| {
            modal.window == dialog && !modal.ending && modal.result.is_none()
        })
    }

    pub(crate) fn modal_result(&self, dialog: WindowHandle) -> Option<i32> {
        self.modals
            .iter()
            .flatten()
            .find(|modal| modal.window == dialog)?
            .result
    }
}
