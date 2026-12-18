//! Transient presentation state for the inline add palette.
//!
//! Nothing in this state is serialized into the project or scene document.

use raf_core::scene::SceneNodeId;
use raf_ui::{UiMotionSpec, UiTween};

use super::registry::InlinePalettePage;

#[derive(Debug, Clone)]
pub struct InlineRenameDraft {
    pub target: SceneNodeId,
    pub value: String,
}

#[derive(Debug, Clone, Copy)]
pub struct InlineSecondaryClick {
    pub press_position: [f32; 2],
    pub moved: bool,
}

pub struct InlinePaletteState {
    open: bool,
    page: InlinePalettePage,
    anchor: [f32; 2],
    attach_to_selection: bool,
    pub audio_query: String,
    pub particle_query: String,
    pub image_query: String,
    pub rename: Option<InlineRenameDraft>,
    pub motion: UiTween,
    pub secondary_click: Option<InlineSecondaryClick>,
}

impl Default for InlinePaletteState {
    fn default() -> Self {
        Self {
            open: false,
            page: InlinePalettePage::Root,
            anchor: [0.0, 0.0],
            attach_to_selection: false,
            audio_query: String::new(),
            particle_query: String::new(),
            image_query: String::new(),
            rename: None,
            motion: UiTween::new(0.0, UiMotionSpec::tooltip()),
            secondary_click: None,
        }
    }
}

impl InlinePaletteState {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn page(&self) -> InlinePalettePage {
        self.page
    }

    pub fn anchor(&self) -> [f32; 2] {
        self.anchor
    }

    pub fn attach_to_selection(&self) -> bool {
        self.attach_to_selection
    }

    pub fn open_at(&mut self, anchor: [f32; 2]) {
        let already_open = self.open;
        self.open = true;
        self.page = InlinePalettePage::Root;
        self.anchor = anchor;
        self.attach_to_selection = false;
        self.audio_query.clear();
        self.particle_query.clear();
        self.image_query.clear();
        self.rename = None;
        if already_open {
            self.motion.set_immediate(1.0);
        } else {
            self.motion.set_immediate(0.0);
            self.motion.set_target(1.0);
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        self.page = InlinePalettePage::Root;
        self.rename = None;
        self.attach_to_selection = false;
        self.motion.set_immediate(0.0);
    }

    pub fn enter_page(&mut self, page: InlinePalettePage) {
        if self.page == page {
            return;
        }
        self.page = page;
        self.rename = None;
        if page != InlinePalettePage::Particles {
            self.particle_query.clear();
        }
        if page != InlinePalettePage::Audio {
            self.audio_query.clear();
        }
        if page != InlinePalettePage::FaceImage {
            self.image_query.clear();
        }
    }

    pub fn back(&mut self) {
        if let Some(parent) = self.page.back_page() {
            self.page = parent;
            self.rename = None;
        }
    }

    pub fn set_attach_mode(&mut self, attach: bool) {
        self.attach_to_selection = attach;
    }

    pub fn begin_rename(&mut self, target: SceneNodeId, current_name: String) {
        self.rename = Some(InlineRenameDraft {
            target,
            value: current_name,
        });
    }

    pub fn cancel_rename(&mut self) {
        self.rename = None;
    }

    pub fn set_rename_value(&mut self, value: &str) {
        if let Some(draft) = self.rename.as_mut() {
            draft.value = value.to_string();
        }
    }

    pub fn tick(&mut self, delta_seconds: f32, reduced_motion: bool) {
        if self.open {
            self.motion.advance(delta_seconds, reduced_motion);
        }
    }
}
