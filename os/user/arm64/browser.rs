//! Button focus for the file list. The last position returns to the console.
#[derive(Default)]
pub struct Browser {
    pub persistent: bool,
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

impl Browser {
    // Coordinates in the top-down 540 x 300 panel surface.
    pub fn tap(&mut self, x: usize, y: usize) -> bool {
        if self.preview {
            if (318..476).contains(&x) && (180..222).contains(&y) {
                self.preview = false;
            }
        } else if (42..258).contains(&y) && (6..534).contains(&x) {
            let item = (x - 6) / 264 * 8 + (y - 42) / 27;
            if item < self.count {
                self.selected = item;
                self.preview = true;
            }
        } else if x >= 430 && y >= 261 {
            return false;
        }
        true
    }
}

#[test]
fn taps_use_both_columns_and_respect_the_modal() {
    let mut b = Browser {
        count: 10,
        ..Default::default()
    };
    assert!(b.tap(320, 130));
    assert!(!b.preview);
    assert!(b.tap(320, 81));
    assert!(b.preview && b.selected == 9);
    assert!(b.tap(480, 280));
    assert!(b.preview);
    assert!(b.tap(370, 198));
    assert!(!b.preview);
    assert!(!b.tap(480, 280));
}
