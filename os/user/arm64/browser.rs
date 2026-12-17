//! Button focus for the /tmp list. The last position returns to the console.
#[derive(Default)]
pub struct Browser {
    pub selected: usize,
    pub count: usize,
    pub preview: bool,
}

impl Browser {
    // Returns false when power activates the final "Close" item.
    pub fn press(&mut self, key: u8) -> bool {
        if self.preview {
            if key == b'p' {
                self.preview = false;
            }
        } else {
            match key {
                b'u' => self.selected = (self.selected + self.count) % (self.count + 1),
                b'd' => self.selected = (self.selected + 1) % (self.count + 1),
                b'p' if self.selected == self.count => return false,
                b'p' => self.preview = true,
                _ => (),
            }
        }
        true
    }
}

#[test]
fn preview_keeps_focus_and_close_wraps() {
    let mut b = Browser::default();
    assert!(!b.press(b'p'));
    b.count = 2;
    for key in b"dpu" {
        assert!(b.press(*key));
    }
    assert!(b.preview);
    assert_eq!(b.selected, 1);
    assert!(b.press(b'p'));
    assert!(!b.preview);
    assert_eq!(b.selected, 1);
    for key in b"ddu" {
        assert!(b.press(*key));
    }
    assert!(!b.press(b'p'));
}
