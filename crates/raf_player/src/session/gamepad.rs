//! Local gamepad input. Disconnected controllers are probed at most twice per second.
use raf_script::InputSnapshot;
#[repr(C)]
#[derive(Default)]
struct State {
    packet: u32,
    buttons: u16,
    left: u8,
    right: u8,
    lx: i16,
    ly: i16,
    rx: i16,
    ry: i16,
}
#[link(name = "xinput1_4")]
unsafe extern "system" {
    fn XInputGetState(index: u32, state: *mut State) -> u32;
}
#[derive(Default)]
pub(super) struct Pad {
    retry: Option<std::time::Instant>,
    previous: u16,
    focus: bool,
}
impl Pad {
    pub(super) fn sample(&mut self, input: &mut InputSnapshot, dt: f64) {
        if self.retry.is_some_and(|at| at.elapsed().as_millis() < 500) {
            return;
        }
        let mut state = State::default();
        // SAFETY: State matches the two C structs in XINPUT_STATE. The system
        // call writes one initialized stack slot and does not retain its address.
        if unsafe { XInputGetState(0, &mut state) } != 0 {
            self.retry = Some(std::time::Instant::now());
            self.previous = 0;
            self.focus = false;
            return;
        }
        self.retry = None;
        let mut buttons = state.buttons;
        for (mask, on) in [
            (1, state.ly > 8200),
            (2, state.ly < -8200),
            (4, state.lx < -8200),
            (8, state.lx > 8200),
        ] {
            if on {
                buttons |= mask
            }
        }
        for (mask, key) in [
            (1, "w"),
            (2, "s"),
            (4, "a"),
            (8, "d"),
            (0x40, "shift"),
            (0x1000, "space"),
            (0x4000, "e"),
            (0x8000, "f"),
            (0x2000, "r"),
        ] {
            if buttons & mask != 0 {
                input.keys_held.push(key.into());
                if self.previous & mask == 0 {
                    input.keys_pressed.push(key.into())
                }
            } else if self.previous & mask != 0 {
                input.keys_released.push(key.into())
            }
        }
        self.previous = buttons;
        // The left trigger is a focus binding of its own. It never shares the
        // mouse channel, and the hysteresis keeps a resting trigger from
        // latching the focus on.
        const TRIGGER_PRESS: u8 = 140;
        const TRIGGER_RELEASE: u8 = 60;
        let trigger = state.left > if self.focus {
            TRIGGER_RELEASE
        } else {
            TRIGGER_PRESS
        };
        if trigger {
            input.keys_held.push("pad:1".into());
            if !self.focus {
                input.keys_pressed.push("pad:1".into())
            }
        } else if self.focus {
            input.keys_released.push("pad:1".into())
        }
        self.focus = trigger;
        let axis = |v: i16| {
            let f = v as f32;
            f.signum() * (f.abs() - 8500.).max(0.) / 24268.
        };
        let amount = (dt.clamp(0., 0.05) * 530.) as f32;
        let x = axis(state.rx);
        let y = axis(state.ry);
        if x != 0. || y != 0. {
            input.keys_held.push("pad_look".into());
            input.mouse_delta[0] += x * amount;
            input.mouse_delta[1] -= y * amount;
        }
    }
}
