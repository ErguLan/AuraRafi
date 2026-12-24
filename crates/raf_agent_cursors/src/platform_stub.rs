//! Minimal non-Windows fallback. Polling, feed parsing, event logging and
//! heartbeat metadata still run, but overlay drawing is hidden because the
//! layered window backend is Windows-only.

use crate::render::Frame;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub struct OverlayWindow;

impl OverlayWindow {
    pub fn new() -> Result<Self, String> {
        Ok(Self)
    }

    pub fn present<F: FnOnce(&mut Frame)>(
        &mut self,
        _rect: OverlayRect,
        _draw: F,
    ) -> Result<(), String> {
        Ok(())
    }

    pub fn hide(&mut self) {}

    pub fn pump(&mut self) {}
}

pub fn startup_notice() -> Option<&'static str> {
    Some("native overlay window is only available on Windows; running in hidden stub mode")
}

pub fn find_editor_rect(_pid: u32) -> Option<OverlayRect> {
    None
}

pub fn process_is_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        std::path::Path::new("/proc").join(pid.to_string()).exists()
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}
