//! Declarative registry for the contextual inline add palette.
//!
//! The retained surface renders these descriptors; this module owns no layout
//! or scene mutation. Entries, primitive specs, light kinds and tools are
//! data so new inline actions do not grow the surface builder.

use raf_core::config::Language;
use raf_core::scene::{LightKind, Primitive};
use raf_ui::UiIconId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlinePalettePage {
    Root,
    Primitives,
    Camera,
    Light,
    Audio,
    Particles,
    Beta,
    FaceImage,
}

impl InlinePalettePage {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Root => "root",
            Self::Primitives => "primitives",
            Self::Camera => "camera",
            Self::Light => "light",
            Self::Audio => "audio",
            Self::Particles => "particles",
            Self::Beta => "beta",
            Self::FaceImage => "face_image",
        }
    }

    pub const fn title_key(self) -> &'static str {
        match self {
            Self::Root => "inline_palette.page.root",
            Self::Primitives => "inline_palette.page.primitives",
            Self::Camera => "inline_palette.page.camera",
            Self::Light => "inline_palette.page.light",
            Self::Audio => "inline_palette.page.audio",
            Self::Particles => "inline_palette.page.particles",
            Self::Beta => "inline_palette.page.beta",
            Self::FaceImage => "inline_palette.page.face_image",
        }
    }

    pub const fn back_page(self) -> Option<Self> {
        match self {
            Self::Root => None,
            Self::FaceImage => Some(Self::Beta),
            _ => Some(Self::Root),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlinePaletteEntryAction {
    CreateEmptyEntity,
    OpenPage(InlinePalettePage),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InlinePaletteEntry {
    pub id: &'static str,
    pub icon: UiIconId,
    pub label_key: &'static str,
    pub description_key: &'static str,
    pub action: InlinePaletteEntryAction,
    pub beta: bool,
}

pub const ROOT_ENTRIES: &[InlinePaletteEntry] = &[
    InlinePaletteEntry {
        id: "entity",
        icon: UiIconId::Entity,
        label_key: "inline_palette.entry.entity",
        description_key: "inline_palette.entry.entity_desc",
        action: InlinePaletteEntryAction::CreateEmptyEntity,
        beta: false,
    },
    InlinePaletteEntry {
        id: "primitives",
        icon: UiIconId::Cube,
        label_key: "inline_palette.entry.primitives",
        description_key: "inline_palette.entry.primitives_desc",
        action: InlinePaletteEntryAction::OpenPage(InlinePalettePage::Primitives),
        beta: false,
    },
    InlinePaletteEntry {
        id: "camera",
        icon: UiIconId::Camera,
        label_key: "inline_palette.entry.camera",
        description_key: "inline_palette.entry.camera_desc",
        action: InlinePaletteEntryAction::OpenPage(InlinePalettePage::Camera),
        beta: false,
    },
    InlinePaletteEntry {
        id: "light",
        icon: UiIconId::Sun,
        label_key: "inline_palette.entry.light",
        description_key: "inline_palette.entry.light_desc",
        action: InlinePaletteEntryAction::OpenPage(InlinePalettePage::Light),
        beta: false,
    },
    InlinePaletteEntry {
        id: "audio",
        icon: UiIconId::Audio,
        label_key: "inline_palette.entry.audio",
        description_key: "inline_palette.entry.audio_desc",
        action: InlinePaletteEntryAction::OpenPage(InlinePalettePage::Audio),
        beta: false,
    },
    InlinePaletteEntry {
        id: "particles",
        icon: UiIconId::Particles,
        label_key: "inline_palette.entry.particles",
        description_key: "inline_palette.entry.particles_desc",
        action: InlinePaletteEntryAction::OpenPage(InlinePalettePage::Particles),
        beta: false,
    },
    InlinePaletteEntry {
        id: "beta",
        icon: UiIconId::Graph,
        label_key: "inline_palette.entry.beta",
        description_key: "inline_palette.entry.beta_desc",
        action: InlinePaletteEntryAction::OpenPage(InlinePalettePage::Beta),
        beta: true,
    },
];

pub fn root_entry(id: &str) -> Option<&'static InlinePaletteEntry> {
    ROOT_ENTRIES.iter().find(|entry| entry.id == id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InlinePrimitiveSpec {
    pub primitive: Primitive,
    pub description_key: &'static str,
}

pub const PRIMITIVE_SPECS: &[InlinePrimitiveSpec] = &[
    InlinePrimitiveSpec {
        primitive: Primitive::Cube,
        description_key: "inline_palette.primitive.cube_desc",
    },
    InlinePrimitiveSpec {
        primitive: Primitive::Sphere,
        description_key: "inline_palette.primitive.sphere_desc",
    },
    InlinePrimitiveSpec {
        primitive: Primitive::Plane,
        description_key: "inline_palette.primitive.plane_desc",
    },
    InlinePrimitiveSpec {
        primitive: Primitive::Cylinder,
        description_key: "inline_palette.primitive.cylinder_desc",
    },
    InlinePrimitiveSpec {
        primitive: Primitive::Capsule,
        description_key: "inline_palette.primitive.capsule_desc",
    },
];

pub fn primitive_icon(primitive: Primitive) -> UiIconId {
    match primitive {
        Primitive::Cube => UiIconId::Cube,
        Primitive::Sphere => UiIconId::Sphere,
        Primitive::Plane => UiIconId::Plane,
        Primitive::Cylinder => UiIconId::Cylinder,
        Primitive::Capsule => UiIconId::Capsule,
        _ => UiIconId::Cube,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InlineLightSpec {
    pub kind: LightKind,
    pub slug: &'static str,
    pub label_key: &'static str,
    pub description_key: &'static str,
    pub icon: UiIconId,
}

pub const LIGHT_SPECS: &[InlineLightSpec] = &[
    InlineLightSpec {
        kind: LightKind::Point,
        slug: "point",
        label_key: "inline_palette.light.point",
        description_key: "inline_palette.light.point_desc",
        icon: UiIconId::Sun,
    },
    InlineLightSpec {
        kind: LightKind::Spot,
        slug: "spot",
        label_key: "inline_palette.light.spot",
        description_key: "inline_palette.light.spot_desc",
        icon: UiIconId::Focus,
    },
];

pub fn light_spec(slug: &str) -> Option<&'static InlineLightSpec> {
    LIGHT_SPECS.iter().find(|spec| spec.slug == slug)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InlineToolSpec {
    pub id: &'static str,
    pub icon: UiIconId,
    pub label_key: &'static str,
    pub tooltip_key: &'static str,
    pub disabled_key: &'static str,
    pub selection_required: bool,
}

pub const TOOLS: &[InlineToolSpec] = &[
    InlineToolSpec {
        id: "add",
        icon: UiIconId::Add,
        label_key: "inline_palette.tool.add",
        tooltip_key: "inline_palette.tool.add_tip",
        disabled_key: "inline_palette.tool.add_tip",
        selection_required: false,
    },
    InlineToolSpec {
        id: "duplicate",
        icon: UiIconId::Copy,
        label_key: "inline_palette.tool.duplicate",
        tooltip_key: "inline_palette.tool.duplicate_tip",
        disabled_key: "inline_palette.tool.requires_selection",
        selection_required: true,
    },
    InlineToolSpec {
        id: "copy",
        icon: UiIconId::File,
        label_key: "inline_palette.tool.copy",
        tooltip_key: "inline_palette.tool.copy_tip",
        disabled_key: "inline_palette.tool.requires_selection",
        selection_required: true,
    },
    InlineToolSpec {
        id: "paste",
        icon: UiIconId::Folder,
        label_key: "inline_palette.tool.paste",
        tooltip_key: "inline_palette.tool.paste_tip",
        disabled_key: "inline_palette.tool.paste_empty",
        selection_required: false,
    },
    InlineToolSpec {
        id: "focus",
        icon: UiIconId::Focus,
        label_key: "inline_palette.tool.focus",
        tooltip_key: "inline_palette.tool.focus_tip",
        disabled_key: "inline_palette.tool.requires_selection",
        selection_required: true,
    },
    InlineToolSpec {
        id: "rename",
        icon: UiIconId::Pencil,
        label_key: "inline_palette.tool.rename",
        tooltip_key: "inline_palette.tool.rename_tip",
        disabled_key: "inline_palette.tool.requires_selection",
        selection_required: true,
    },
    InlineToolSpec {
        id: "delete",
        icon: UiIconId::Trash,
        label_key: "inline_palette.tool.delete",
        tooltip_key: "inline_palette.tool.delete_tip",
        disabled_key: "inline_palette.tool.requires_selection",
        selection_required: true,
    },
    InlineToolSpec {
        id: "snap_grid",
        icon: UiIconId::Magnet,
        label_key: "inline_palette.tool.snap_grid",
        tooltip_key: "inline_palette.tool.snap_grid_tip",
        disabled_key: "inline_palette.tool.requires_selection",
        selection_required: true,
    },
];

pub fn tool_spec(id: &str) -> Option<&'static InlineToolSpec> {
    TOOLS.iter().find(|tool| tool.id == id)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BetaActionSpec {
    OpenFaceImage,
    AttachSpawnMarker,
    AttachTriggerVolume,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InlineBetaSpec {
    pub id: &'static str,
    pub icon: UiIconId,
    pub label_key: &'static str,
    pub description_key: &'static str,
    pub action: BetaActionSpec,
    pub selection_required: bool,
}

pub const BETA_SPECS: &[InlineBetaSpec] = &[
    InlineBetaSpec {
        id: "face_image",
        icon: UiIconId::Frame,
        label_key: "inline_palette.beta.face_image",
        description_key: "inline_palette.beta.face_image_desc",
        action: BetaActionSpec::OpenFaceImage,
        selection_required: true,
    },
    InlineBetaSpec {
        id: "spawn_marker",
        icon: UiIconId::Entity,
        label_key: "inline_palette.beta.spawn_marker",
        description_key: "inline_palette.beta.spawn_marker_desc",
        action: BetaActionSpec::AttachSpawnMarker,
        selection_required: true,
    },
    InlineBetaSpec {
        id: "trigger_volume",
        icon: UiIconId::Physics,
        label_key: "inline_palette.beta.trigger_volume",
        description_key: "inline_palette.beta.trigger_volume_desc",
        action: BetaActionSpec::AttachTriggerVolume,
        selection_required: true,
    },
];

pub fn particle_template_label_key(slug: &str) -> &'static str {
    match slug {
        "blank" => "inline_palette.template.blank",
        "fire" => "inline_palette.template.fire",
        "smoke" => "inline_palette.template.smoke",
        "sparks" => "inline_palette.template.sparks",
        "rain" => "inline_palette.template.rain",
        "dust" => "inline_palette.template.dust",
        "magic" => "inline_palette.template.magic",
        _ => "inline_palette.template.asset",
    }
}

pub fn particle_template_description_key(slug: &str) -> &'static str {
    match slug {
        "blank" => "inline_palette.template.blank_desc",
        "fire" => "inline_palette.template.fire_desc",
        "smoke" => "inline_palette.template.smoke_desc",
        "sparks" => "inline_palette.template.sparks_desc",
        "rain" => "inline_palette.template.rain_desc",
        "dust" => "inline_palette.template.dust_desc",
        "magic" => "inline_palette.template.magic_desc",
        _ => "inline_palette.template.asset_desc",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParticlePickerItem {
    Template {
        slug: &'static str,
        label_key: &'static str,
        description_key: &'static str,
    },
    Asset {
        row: String,
        display_name: String,
    },
}

/// Shared picker view model for the inline palette and the Inspector Add
/// Component modal. Templates come from the embedded registry; project assets
/// come from the live catalog. Both surfaces consume the same item list.
pub fn particle_picker_items(
    asset_rows: &[String],
    query: &str,
    language: Language,
) -> Vec<ParticlePickerItem> {
    let needle = query.trim().to_ascii_lowercase();
    let mut items = Vec::new();
    for template in crate::particle_assets::TEMPLATES {
        let label_key = particle_template_label_key(template.slug);
        let localized = raf_core::i18n::t(label_key, language).to_ascii_lowercase();
        let label_matches = needle.is_empty()
            || localized.contains(&needle)
            || template.slug.to_ascii_lowercase().contains(&needle)
            || template.name.to_ascii_lowercase().contains(&needle);
        if label_matches {
            items.push(ParticlePickerItem::Template {
                slug: template.slug,
                label_key,
                description_key: particle_template_description_key(template.slug),
            });
        }
    }
    for row in asset_rows {
        let lower = row.to_ascii_lowercase();
        if !lower.ends_with(".rafparticle") {
            continue;
        }
        let display_name = std::path::Path::new(row)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(row.as_str())
            .to_string();
        if needle.is_empty()
            || display_name.to_ascii_lowercase().contains(&needle)
            || lower.contains(&needle)
        {
            items.push(ParticlePickerItem::Asset {
                row: row.clone(),
                display_name,
            });
        }
        if items.len() >= 64 {
            break;
        }
    }
    items
}

pub fn matching_project_assets(
    asset_rows: &[String],
    extensions: &[&str],
    query: &str,
) -> Vec<String> {
    let needle = query.trim().to_ascii_lowercase();
    asset_rows
        .iter()
        .filter(|row| {
            let lower = row.to_ascii_lowercase();
            extensions.iter().any(|extension| {
                let suffix = format!(".{extension}");
                lower.ends_with(&suffix)
            }) && (needle.is_empty() || lower.contains(&needle))
        })
        .cloned()
        .collect()
}

pub const AUDIO_EXTENSIONS: &[&str] = &["wav", "mp3", "ogg", "flac"];
pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "bmp", "tga", "webp"];
