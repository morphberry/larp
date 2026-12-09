//! Controller input for couch use (Steam Input presents the controller as XInput):
//! D-pad / left stick move focus, A presses, B quits, LB / RB switch pages, Start plays.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Up,
    Down,
    Left,
    Right,
    A,
    B,
    Lb,
    Rb,
    Start,
}

// XInput button bits.
const DPAD_UP: u16 = 0x0001;
const DPAD_DOWN: u16 = 0x0002;
const DPAD_LEFT: u16 = 0x0004;
const DPAD_RIGHT: u16 = 0x0008;
const START: u16 = 0x0010;
const LB: u16 = 0x0100;
const RB: u16 = 0x0200;
const A: u16 = 0x1000;
const B: u16 = 0x2000;
/// Stick travel that counts as a direction (of ±32767).
const STICK: i16 = 16000;
/// Held directions repeat after this long, then this often (seconds).
const REPEAT_AFTER: f64 = 0.35;
const REPEAT_EVERY: f64 = 0.12;

/// Edge and repeat tracking over polled states.
#[derive(Default)]
pub struct Pad {
    last: u16,
    held_since: [f64; 4],
    last_fire: [f64; 4],
}

impl Pad {
    /// One poll: the buttons, the left stick, the time. Returns what to do.
    pub fn update(&mut self, buttons: u16, lx: i16, ly: i16, now: f64) -> Vec<Action> {
        let mut now_bits = buttons;
        if ly > STICK {
            now_bits |= DPAD_UP;
        }
        if ly < -STICK {
            now_bits |= DPAD_DOWN;
        }
        if lx < -STICK {
            now_bits |= DPAD_LEFT;
        }
        if lx > STICK {
            now_bits |= DPAD_RIGHT;
        }
        let pressed = now_bits & !self.last;
        let mut out = Vec::new();
        for (i, (bit, act)) in [(DPAD_UP, Action::Up), (DPAD_DOWN, Action::Down), (DPAD_LEFT, Action::Left), (DPAD_RIGHT, Action::Right)]
            .into_iter()
            .enumerate()
        {
            if pressed & bit != 0 {
                self.held_since[i] = now;
                self.last_fire[i] = now;
                out.push(act);
            } else if now_bits & bit != 0
                && now - self.held_since[i] >= REPEAT_AFTER
                && now - self.last_fire[i] >= REPEAT_EVERY
            {
                self.last_fire[i] = now;
                out.push(act);
            }
        }
        for (bit, act) in [(A, Action::A), (B, Action::B), (LB, Action::Lb), (RB, Action::Rb), (START, Action::Start)] {
            if pressed & bit != 0 {
                out.push(act);
            }
        }
        self.last = now_bits;
        out
    }
}

/// XInput polling. Only slots that answered are polled every frame; the others are
/// re-tried every 2 s (polling an empty slot is slow).
#[derive(Default)]
pub struct Poller {
    pad: Pad,
    connected: [bool; 4],
    next_scan: f64,
}

impl Poller {
    #[cfg(windows)]
    pub fn poll(&mut self, now: f64) -> Vec<Action> {
        use windows::Win32::UI::Input::XboxController::{XINPUT_STATE, XInputGetState};
        let scan = now >= self.next_scan;
        if scan {
            self.next_scan = now + 2.0;
        }
        let (mut buttons, mut lx, mut ly) = (0u16, 0i16, 0i16);
        for slot in 0..4u32 {
            if !self.connected[slot as usize] && !scan {
                continue;
            }
            let mut st = XINPUT_STATE::default();
            // SAFETY: plain XInput query into a local struct.
            let ok = unsafe { XInputGetState(slot, &mut st) } == 0;
            self.connected[slot as usize] = ok;
            if ok {
                let g = st.Gamepad;
                buttons |= g.wButtons.0;
                if g.sThumbLX.unsigned_abs() > lx.unsigned_abs() {
                    lx = g.sThumbLX;
                }
                if g.sThumbLY.unsigned_abs() > ly.unsigned_abs() {
                    ly = g.sThumbLY;
                }
            }
        }
        self.pad.update(buttons, lx, ly, now)
    }

    #[cfg(not(windows))]
    pub fn poll(&mut self, now: f64) -> Vec<Action> {
        let _ = (&self.connected, self.next_scan);
        self.pad.update(0, 0, 0, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presses_fire_once_and_held_directions_repeat() {
        let mut p = Pad::default();
        assert_eq!(p.update(A, 0, 0, 0.0), [Action::A]);
        assert_eq!(p.update(A, 0, 0, 0.1), []);
        assert_eq!(p.update(0, 0, 0, 0.2), []);
        assert_eq!(p.update(B | LB, 0, 0, 0.3), [Action::B, Action::Lb]);
        let mut p = Pad::default();
        assert_eq!(p.update(DPAD_DOWN, 0, 0, 0.0), [Action::Down]);
        assert_eq!(p.update(DPAD_DOWN, 0, 0, 0.2), []);
        assert_eq!(p.update(DPAD_DOWN, 0, 0, 0.36), [Action::Down]);
        assert_eq!(p.update(DPAD_DOWN, 0, 0, 0.40), []);
        assert_eq!(p.update(DPAD_DOWN, 0, 0, 0.49), [Action::Down]);
    }

    #[test]
    fn the_left_stick_acts_as_the_d_pad_with_a_dead_zone() {
        let mut p = Pad::default();
        assert_eq!(p.update(0, 9000, -9000, 0.0), []);
        assert_eq!(p.update(0, 0, -20000, 0.1), [Action::Down]);
        assert_eq!(p.update(0, 0, 0, 0.2), []);
        assert_eq!(p.update(0, 20000, 0, 0.3), [Action::Right]);
        assert_eq!(p.update(START | RB, 0, 32767, 0.4), [Action::Up, Action::Rb, Action::Start]);
    }
}
