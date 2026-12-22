//! Folio integration. Never intercept system volume by default. Accept both halves
//! of an accepted press; pass unrelated and unowned events back to Android.
#[derive(Default)]
pub struct Presses {
    down: [bool; 2],
}
impl Presses {
    pub fn reset(&mut self) {
        self.down = [false; 2];
    }
    pub fn route(
        &mut self,
        next: bool,
        press: bool,
        repeat: bool,
        maybe_turn: impl FnOnce(bool) -> bool,
    ) -> bool {
        let slot = usize::from(next);
        if !press {
            return std::mem::take(&mut self.down[slot]);
        }
        if repeat {
            return self.down[slot];
        }
        self.down[slot] = maybe_turn(next);
        self.down[slot]
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn system_volume_is_default_and_only_one_turn_occurs_per_owned_press() {
        let mut r = Presses::default();
        assert!(!r.route(false, true, false, |_| false));
        assert!(!r.route(false, false, false, |_| panic!()));
        assert!(r.route(true, true, false, |next| next));
        assert!(r.route(true, true, true, |_| panic!()));
        assert!(!r.route(false, false, false, |_| panic!()));
        assert!(r.route(true, false, false, |_| panic!()));
        assert!(!r.route(true, false, false, |_| panic!()));
        assert!(r.route(true, true, false, |_| true));
        r.reset();
        assert!(!r.route(true, true, true, |_| panic!()));
    }
}
