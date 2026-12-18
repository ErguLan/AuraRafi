//! Game editor navigation categories for the Hierarchy panel's World and
//! Project Settings views. These are transient presentation state; Electronics
//! keeps its own contract and does not read this module.

use raf_ui::UiIconId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorldSystem {
    #[default]
    Environment,
    Lighting,
    Terrain,
    Navigation,
    Audio,
    PostFx,
    Physics,
    Streaming,
}

impl WorldSystem {
    pub const ALL: [Self; 8] = [
        Self::Environment,
        Self::Lighting,
        Self::Terrain,
        Self::Navigation,
        Self::Audio,
        Self::PostFx,
        Self::Physics,
        Self::Streaming,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Environment => "environment",
            Self::Lighting => "lighting",
            Self::Terrain => "terrain",
            Self::Navigation => "navigation",
            Self::Audio => "audio",
            Self::PostFx => "post_fx",
            Self::Physics => "physics",
            Self::Streaming => "streaming",
        }
    }

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Environment => "world.environment",
            Self::Lighting => "world.lighting",
            Self::Terrain => "world.terrain",
            Self::Navigation => "world.navigation",
            Self::Audio => "world.audio",
            Self::PostFx => "world.post_fx",
            Self::Physics => "world.physics",
            Self::Streaming => "world.streaming",
        }
    }

    pub const fn description_key(self) -> &'static str {
        match self {
            Self::Environment => "world.environment.desc",
            Self::Lighting => "world.lighting.desc",
            Self::Terrain => "world.terrain.desc",
            Self::Navigation => "world.navigation.desc",
            Self::Audio => "world.audio.desc",
            Self::PostFx => "world.post_fx.desc",
            Self::Physics => "world.physics.desc",
            Self::Streaming => "world.streaming.desc",
        }
    }

    pub const fn icon(self) -> UiIconId {
        match self {
            Self::Environment => UiIconId::Sky,
            Self::Lighting => UiIconId::Sun,
            Self::Terrain => UiIconId::Terrain,
            Self::Navigation => UiIconId::Navigation,
            Self::Audio => UiIconId::Audio,
            Self::PostFx => UiIconId::PostFx,
            Self::Physics => UiIconId::Physics,
            Self::Streaming => UiIconId::Streaming,
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|system| system.slug() == slug.trim())
    }

    pub const fn uses_lighting_panel(self) -> bool {
        matches!(self, Self::Environment | Self::Lighting)
    }
}

/// Top-level project settings groups rendered by the Game settings modal.
/// Electronics keeps its existing single scroll inside the dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProjectSettingsCategory {
    #[default]
    General,
    Editor,
    Graphics,
    World,
    Runtime,
    Scripting,
}

impl ProjectSettingsCategory {
    pub const ALL: [Self; 6] = [
        Self::General,
        Self::Editor,
        Self::Graphics,
        Self::World,
        Self::Runtime,
        Self::Scripting,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Editor => "editor",
            Self::Graphics => "graphics",
            Self::World => "world",
            Self::Runtime => "runtime",
            Self::Scripting => "scripting",
        }
    }

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::General => "project_settings.category.general",
            Self::Editor => "project_settings.category.editor",
            Self::Graphics => "project_settings.category.graphics",
            Self::World => "project_settings.category.world",
            Self::Runtime => "project_settings.category.runtime",
            Self::Scripting => "project_settings.category.scripting",
        }
    }

    pub const fn icon(self) -> UiIconId {
        match self {
            Self::General => UiIconId::Project,
            Self::Editor => UiIconId::Frame,
            Self::Graphics => UiIconId::ScenePreview,
            Self::World => UiIconId::World,
            Self::Runtime => UiIconId::Performance,
            Self::Scripting => UiIconId::Script,
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|category| category.slug() == slug.trim())
    }
}
