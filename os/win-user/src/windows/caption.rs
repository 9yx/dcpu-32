use crate::{Error, Name, User, Window, WindowHandle, MAX_WINDOWS, MAX_WINDOW_CAPTION_BYTES};

type CaptionText = Name<MAX_WINDOW_CAPTION_BYTES>;

/// A caption allocated in this USER instance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(transparent)]
pub struct CaptionHandle(u32);

impl CaptionHandle {
    pub const fn raw(self) -> u32 {
        self.0
    }

    pub(super) const fn from_raw(value: u32) -> Self {
        Self(value)
    }
}

pub(crate) struct Captions {
    entries: [Option<(CaptionHandle, CaptionText)>; 2 * MAX_WINDOWS],
    next: u32,
}

impl Captions {
    pub(crate) const fn new() -> Self {
        Self { entries: [None; 2 * MAX_WINDOWS], next: 1 }
    }

    fn index(&self, handle: CaptionHandle) -> Option<usize> {
        self.entries.iter().position(|entry| entry.is_some_and(|(id, _)| id == handle))
    }

    fn get(&self, handle: CaptionHandle) -> Result<&CaptionText, Error> {
        let index = self.index(handle).ok_or(Error::InvalidResource)?;
        Ok(&self.entries[index].as_ref().unwrap().1)
    }

    pub(super) fn insert(&mut self, text: CaptionText, reuse: Option<CaptionHandle>) -> Result<CaptionHandle, Error> {
        let index = reuse.and_then(|handle| self.index(handle))
            .or_else(|| self.entries.iter().position(Option::is_none))
            .ok_or(Error::Capacity)?;
        let handle = CaptionHandle(self.next);
        self.next = self.next.checked_add(1).ok_or(Error::Capacity)?;
        self.entries[index] = Some((handle, text));
        Ok(handle)
    }

    fn remove(&mut self, handle: CaptionHandle) -> Result<(), Error> {
        let index = self.index(handle).ok_or(Error::InvalidResource)?;
        self.entries[index] = None;
        Ok(())
    }

    pub(super) fn clear(&mut self) {
        self.entries.fill(None);
    }
}

impl User {
    pub fn create_caption(&mut self, text: &[u8]) -> Result<CaptionHandle, Error> {
        self.captions.insert(Name::new(text)?, None)
    }

    pub fn caption_text(&self, caption: CaptionHandle) -> Result<&[u8], Error> {
        Ok(self.captions.get(caption)?.as_bytes())
    }

    /// Release a caption handle after it has been detached from all windows.
    pub fn free_caption(&mut self, caption: CaptionHandle) -> Result<(), Error> {
        if self.windows.iter().flatten().any(|window| window.caption == Some(caption)) {
            return Err(Error::InvalidParameter);
        }
        self.captions.remove(caption)
    }

    pub fn window_caption(&self, window: WindowHandle) -> Result<Option<CaptionHandle>, Error> {
        Ok(self.window(window)?.caption)
    }

    /// Exchange GWW_HWNDTEXT. The previous caption stays allocated for the caller.
    pub fn set_window_caption(
        &mut self, window: WindowHandle, caption: Option<CaptionHandle>,
    ) -> Result<Option<CaptionHandle>, Error> {
        let node = self.window(window)?;
        let next = caption.map(|caption| self.captions.get(caption)).transpose()?;
        let changed = self.caption_name(node).as_bytes() != next.map_or(&[][..], Name::as_bytes);
        let previous = core::mem::replace(&mut self.window_mut(window)?.caption, caption);
        self.caption_updated(window, changed)?;
        Ok(previous)
    }

    pub(crate) fn caption_name(&self, window: &Window) -> &CaptionText {
        window.caption.map_or(&CaptionText::EMPTY, |handle| {
            self.captions.get(handle).expect("live windows retain their caption")
        })
    }

    pub(super) fn replace_owned_caption(&mut self, window: WindowHandle, text: CaptionText) -> Result<(), Error> {
        let node = self.window(window)?;
        let changed = self.caption_name(node) != &text;
        let reused = node.caption.filter(|&caption| !self.windows.iter().flatten()
            .any(|candidate| candidate.handle != window && candidate.caption == Some(caption)));
        let next = if text.as_bytes().is_empty() {
            None
        } else {
            Some(self.captions.insert(text, reused)?)
        };
        self.window_mut(window)?.caption = next;
        if let Some(previous) = reused.filter(|_| next.is_none()) {
            self.captions.remove(previous)?;
        }
        self.caption_updated(window, changed)
    }

    pub(super) fn reclaim_caption(&mut self, caption: Option<CaptionHandle>) {
        if let Some(caption) = caption {
            let _ = self.free_caption(caption);
        }
    }

    fn caption_updated(&mut self, window: WindowHandle, text_changed: bool) -> Result<(), Error> {
        if text_changed && self.window(window)?.session_ready {
            self.published_top_level = None;
            let _ = self.sync_session_top_level();
        }
        self.invalidate_caption(window);
        self.invalidate_rect(window, None, true)
    }
}
