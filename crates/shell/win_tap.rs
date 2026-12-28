//! The only recognized gesture is a bare Windows key. Other keys mean
//! cancellation. There is no character buffer, key history or app list.

pub const LEFT: u32 = 0x5b;
pub const RIGHT: u32 = 0x5c;
pub const TAG: usize = 0x4442_4152; // same private marker as platform/keys.rs

#[derive(Default)]
pub struct Press {
    key: u32,
    foreground: usize,
    chord: bool,
}

impl Press {
    pub fn claimed(&self) -> bool {
        self.foreground != 0
    }

    /// Called on physical Win presses only. Repeats cannot acquire a tap
    /// that started elsewhere or reset a chord to a bare key.
    pub fn begin(&mut self, key: u32, already_held: bool, modifiers: bool, eligible: impl FnOnce() -> Option<usize>) -> bool {
        if already_held {
            self.chord |= self.key != key || modifiers;
        } else {
            *self = Self { key, foreground: if modifiers { 0 } else { eligible().unwrap_or(0) }, chord: false };
        }
        self.claimed()
    }

    pub fn cancel(&mut self) {
        self.chord = true;
    }

    /// Give every physical release back to Windows unless the entire bare
    /// gesture began and ended on the same eligible foreground window.
    pub fn finish(&mut self, key: u32, foreground: usize, modifiers: bool) -> bool {
        let press = std::mem::take(self);
        press.claimed() && !press.chord && !modifiers && press.key == key && press.foreground == foreground
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_taps_and_repeats_have_one_owner_and_one_release() {
        for key in [LEFT, RIGHT] {
            let mut press = Press::default();
            for window in 1..=50 {
                assert!(press.begin(key, false, false, || Some(window)));
                for _ in 0..5 {
                    assert!(press.begin(key, true, false, || panic!()));
                }
                assert!(press.finish(key, window, false));
                assert!(!press.finish(key, window, false));
                assert!(!press.claimed());
            }
        }
    }

    #[test]
    fn unapproved_or_native_presses_never_migrate_to_the_helper() {
        for key in [LEFT, RIGHT] {
            let mut p = Press::default();
            assert!(!p.begin(key, false, false, || None));
            assert!(!p.begin(key, true, false, || panic!()));
            assert!(!p.finish(key, 1, false));
            assert!(!p.begin(key, false, true, || panic!()));
            assert!(!p.finish(key, 1, false));
            assert!(p.begin(key, false, false, || Some(1)));
            // A missing release (for example, locking the computer) cannot
            // affect the next press in an ordinary app.
            assert!(!p.begin(key, false, false, || None));
            assert!(!p.finish(key, 1, false));
        }
    }

    #[test]
    fn chords_modifiers_and_focus_changes_stay_native() {
        for key in [LEFT, RIGHT] {
            for other in [LEFT, RIGHT] {
                for foreground in [0, 1, 2] {
                    for chord in [false, true] {
                        for modifier in [false, true] {
                            let mut p = Press::default();
                            assert!(p.begin(key, false, false, || Some(1)));
                            if chord {
                                p.cancel();
                            }
                            assert!(p.begin(other, true, false, || panic!()));
                            assert_eq!(p.finish(key, foreground, modifier), !modifier && !chord && foreground == 1 && other == key);
                            assert!(!p.finish(other, foreground, false));
                        }
                    }
                }
            }
        }
    }
}
