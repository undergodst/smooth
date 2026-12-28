//! Does the pointer at the top edge want the bar, or a tab of the browser that is there too?
use std::time::{Duration, Instant};

const LONG: Duration = Duration::from_millis(500);
/// A hand is never quite still.
const STILL: i32 = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Look again after a while.
    Wait(u64),
    Reveal,
    Left,
}

/// The pointer rests at the edge. Whoever clicks there or moves along it wants something else.
#[derive(Clone, Copy, Debug)]
pub struct Rest {
    since: Instant,
    x: i32,
    clicked: bool,
}
impl Rest {
    pub fn new(now: Instant, x: i32) -> Rest {
        Rest { since: now, x, clicked: false }
    }
    /// `at`: where the pointer is along the edge, if it is still there. `touches`: at the very end of the screen.
    pub fn step(&mut self, now: Instant, at: Option<i32>, touches: bool, clicked: bool) -> Step {
        let Some(x) = at else { return Step::Left };
        self.clicked |= clicked;
        if self.clicked {
            // Nothing more until it has been elsewhere.
            return Step::Wait(200);
        }
        if !touches || (x - self.x).abs() > STILL {
            (self.since, self.x) = (now, x);
        }
        if now - self.since >= LONG {
            Step::Reveal
        } else {
            Step::Wait(50)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn after(ms: u64, start: Instant) -> Instant {
        start + Duration::from_millis(ms)
    }
    #[test]
    fn resting_calls_the_bar() {
        let t = Instant::now();
        let mut r = Rest::new(t, 100);
        assert_eq!(r.step(after(450, t), Some(105), true, false), Step::Wait(50));
        assert_eq!(r.step(after(500, t), Some(103), true, false), Step::Reveal);
    }
    #[test]
    fn a_click_on_a_tab_does_not() {
        let t = Instant::now();
        let mut r = Rest::new(t, 100);
        assert_eq!(r.step(after(100, t), Some(100), true, true), Step::Wait(200));
        assert_eq!(r.step(after(5000, t), Some(100), true, false), Step::Wait(200));
        assert_eq!(r.step(after(5100, t), None, false, false), Step::Left);
    }
    #[test]
    fn neither_does_moving_along_or_just_below() {
        let t = Instant::now();
        let mut r = Rest::new(t, 100);
        for i in 1..20 {
            assert_eq!(r.step(after(100 * i, t), Some(100 + 20 * i as i32), true, false), Step::Wait(50));
        }
        let mut r = Rest::new(t, 100);
        assert_eq!(r.step(after(900, t), Some(100), false, false), Step::Wait(50));
        assert_eq!(r.step(after(1000, t), Some(100), true, false), Step::Wait(50));
        assert_eq!(r.step(after(1400, t), Some(100), true, false), Step::Reveal);
    }
}
