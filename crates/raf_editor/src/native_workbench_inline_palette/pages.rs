//! Inline palette subpage bodies rendered inside the shared scroll area.

use raf_ui::{
    UiFlow, UiIconId, UiLayout, UiNode, UiNodeKind, UiOverflow, UiScrollAxis, UiSizeMode, UiSpacing,
};

use super::registry::{
    matching_project_assets, InlinePalettePage, AUDIO_EXTENSIONS, BETA_SPECS, IMAGE_EXTENSIONS,
    LIGHT_SPECS, PRIMITIVE_SPECS, ROOT_ENTRIES,
};
use super::surface::{
    label_key, mode_selector, option_row, particle_picker_cards, search_field,
    InlinePaletteSurfaceParams, MUTED,
};
use crate::panels::primitive_create::{primitive_key, primitive_slug};

pub(super) fn build_page_body(
    params: &InlinePaletteSurfaceParams<'_>,
    compact: bool,
    has_selection: bool,
) -> UiNode {
    let style = params.state;
    let mut content = UiNode::new(
        format!("inline.palette.content.{}", style.page().slug()),
        UiNodeKind::Panel,
    )
    .with_layout(UiLayout {
        flow: UiFlow::Column,
        gap: 5.0,
        padding: UiSpacing::same(8.0),
        ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
    });
    let attach = has_selection && style.attach_to_selection();

    match style.page() {
        InlinePalettePage::Root => {
            for entry in ROOT_ENTRIES {
                content = content.with_child(option_row(
                    format!("inline.palette.entry.{}", entry.id),
                    entry.icon,
                    Some(entry.label_key),
                    None,
                    entry.description_key,
                    format!("inline-palette.entry:{}", entry.id),
                    true,
                    entry.beta,
                    compact,
                ));
            }
        }
        InlinePalettePage::Primitives => {
            for spec in PRIMITIVE_SPECS {
                let slug = primitive_slug(spec.primitive);
                content = content.with_child(option_row(
                    format!("inline.palette.primitive.{slug}"),
                    super::registry::primitive_icon(spec.primitive),
                    Some(primitive_key(spec.primitive)),
                    None,
                    spec.description_key,
                    format!("inline-palette.create-primitive:{slug}"),
                    true,
                    false,
                    compact,
                ));
            }
        }
        InlinePalettePage::Camera => {
            content = content.with_child(mode_selector(
                has_selection,
                params.selected_name,
                attach,
                compact,
            ));
            let (label_key, desc_key) = if attach {
                (
                    "inline_palette.camera.attach",
                    "inline_palette.camera.attach_desc",
                )
            } else {
                (
                    "inline_palette.camera.create",
                    "inline_palette.camera.create_desc",
                )
            };
            content = content.with_child(option_row(
                "inline.palette.camera.apply".to_string(),
                UiIconId::Camera,
                Some(label_key),
                None,
                desc_key,
                "inline-palette.camera.apply".to_string(),
                true,
                false,
                compact,
            ));
            content = content.with_child(page_hint(
                "inline.palette.camera.hint",
                "inline_palette.camera.hint",
            ));
        }
        InlinePalettePage::Light => {
            content = content.with_child(mode_selector(
                has_selection,
                params.selected_name,
                attach,
                compact,
            ));
            for spec in LIGHT_SPECS {
                content = content.with_child(option_row(
                    format!("inline.palette.light.{}", spec.slug),
                    spec.icon,
                    Some(spec.label_key),
                    None,
                    spec.description_key,
                    format!("inline-palette.light:{}", spec.slug),
                    true,
                    false,
                    compact,
                ));
            }
            content = content.with_child(page_hint(
                "inline.palette.light.hint",
                "inline_palette.light.hint",
            ));
        }
        InlinePalettePage::Audio => {
            content = content.with_child(mode_selector(
                has_selection,
                params.selected_name,
                attach,
                compact,
            ));
            content = content.with_child(search_field(
                "inline.palette.audio.search",
                "inline_palette.search_audio",
                &style.audio_query,
            ));
            let clips =
                matching_project_assets(params.assets, AUDIO_EXTENSIONS, &style.audio_query);
            if clips.is_empty() {
                content = content.with_child(page_hint(
                    "inline.palette.audio.empty",
                    "inline_palette.audio.empty",
                ));
            } else {
                for row in clips.iter().take(32) {
                    let name = std::path::Path::new(row)
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .unwrap_or(row.as_str());
                    content = content.with_child(option_row(
                        format!("inline.palette.audio.clip.{row}"),
                        UiIconId::Audio,
                        None,
                        Some(name),
                        "inline_palette.audio.clip_desc",
                        format!("inline-palette.audio.pick:{row}"),
                        true,
                        false,
                        compact,
                    ));
                }
            }
        }
        InlinePalettePage::Particles => {
            content = content.with_child(search_field(
                "inline.palette.particles.search",
                "inline_palette.search_particles",
                &style.particle_query,
            ));
            let cards = particle_picker_cards(
                "inline.palette.particle",
                "inline-palette",
                params.assets,
                &style.particle_query,
                params.language,
                has_selection,
                compact,
            );
            if cards.is_empty() {
                content = content.with_child(page_hint(
                    "inline.palette.particles.empty",
                    "inline_palette.particles.empty",
                ));
            }
            for card in cards {
                content = content.with_child(card);
            }
        }
        InlinePalettePage::Beta => {
            for spec in BETA_SPECS {
                let enabled = !spec.selection_required || has_selection;
                let description_key = if enabled {
                    spec.description_key
                } else {
                    "inline_palette.tool.requires_selection"
                };
                content = content.with_child(option_row(
                    format!("inline.palette.beta.{}", spec.id),
                    spec.icon,
                    Some(spec.label_key),
                    None,
                    description_key,
                    format!("inline-palette.beta:{}", spec.id),
                    enabled,
                    true,
                    compact,
                ));
            }
            content = content.with_child(page_hint(
                "inline.palette.beta.hint",
                "inline_palette.beta.hint",
            ));
        }
        InlinePalettePage::FaceImage => {
            if !has_selection {
                content = content.with_child(page_hint(
                    "inline.palette.face_image.requires_selection",
                    "inline_palette.beta.requires_selection",
                ));
            }
            content = content.with_child(search_field(
                "inline.palette.images.search",
                "inline_palette.search_images",
                &style.image_query,
            ));
            let images =
                matching_project_assets(params.assets, IMAGE_EXTENSIONS, &style.image_query);
            if images.is_empty() {
                content = content.with_child(page_hint(
                    "inline.palette.images.empty",
                    "inline_palette.images.empty",
                ));
            }
            for row in images.iter().take(48) {
                let name = row.rsplit('/').next().unwrap_or(row.as_str());
                content = content.with_child(option_row(
                    format!("inline.palette.image.{row}"),
                    UiIconId::Frame,
                    None,
                    Some(name),
                    if has_selection {
                        "inline_palette.face_image.row_desc"
                    } else {
                        "inline_palette.tool.requires_selection"
                    },
                    format!("inline-palette.face-image-pick:{row}"),
                    has_selection,
                    true,
                    compact,
                ));
            }
        }
    }

    UiNode::scroll_view(
        format!("inline.palette.scroll.{}", style.page().slug()),
        UiScrollAxis::Vertical,
    )
    .with_class("inline-palette-scroll")
    .with_layout(UiLayout {
        flow: UiFlow::Column,
        overflow: UiOverflow::ScrollY,
        grow: 1.0,
        ..UiLayout::fill(UiFlow::Column)
    })
    .with_child(content)
}

fn page_hint(id: &str, key: &str) -> UiNode {
    label_key(id, key, MUTED, 10.5).with_layout(UiLayout {
        padding: UiSpacing::xy(6.0, 2.0),
        ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
    })
}
