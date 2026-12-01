//! Declarative import modal for the Assets panel.
//!
//! The surface never touches the filesystem. The host owns the file dialog,
//! the native drop event and the importer:
//!
//! - `assets.import-open` (toolbar) opens this modal and requests focus on
//!   [`ASSETS_IMPORT_NAME_ID`].
//! - `assets.import.browse` asks the host for a file.
//! - `assets.import.drop` is emitted on drag end over the drop zone; the host
//!   resolves the file from its native drop payload.
//! - `assets.import.cancel` closes the modal (Escape, backdrop and close).
//! - `assets.import.confirm` starts the import with the values below.
//! - `assets.import.name` (text), `assets.import.scale` (range),
//!   `assets.import.recenter`, `assets.import.collider` and
//!   `assets.import.textures` (toggles) are transient host state keys.

use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAccessibilityRole, UiAlign, UiEventBinding, UiEventKind, UiFlow,
    UiFontWeight, UiIcon, UiIconId, UiIconSize, UiJustify, UiLayout, UiNode, UiNodeKind,
    UiSizeMode, UiSpacing, UiStyle, UiSurface, UiSurfaceMaterial, UiTextOverflow, UiTextRole,
    UiTextStyle,
};
use raf_ui::{UiAction, UiRange, UiTextInput, UiToggle};

use crate::asset_previews::PreviewState;

use super::menus::overlay_surface;
use super::{ASSETS_IMPORT_MODAL_WIDTH, ASSETS_IMPORT_NAME_ID};

/// Coarse progress reported by the host while the importer runs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AssetsImportPhase {
    Idle,
    Importing { progress: f32 },
    Completed,
    Failed,
}

impl Default for AssetsImportPhase {
    fn default() -> Self {
        Self::Idle
    }
}

/// Import options owned by the host. The modal only renders and emits keys.
#[derive(Debug, Clone, PartialEq)]
pub struct AssetsImportOptions {
    pub name: String,
    pub scale: f32,
    pub recenter: bool,
    pub generate_collider: bool,
    pub import_textures: bool,
}

impl Default for AssetsImportOptions {
    fn default() -> Self {
        Self {
            name: String::new(),
            scale: 1.0,
            recenter: true,
            generate_collider: false,
            import_textures: true,
        }
    }
}

/// Everything the import modal needs to rebuild from data alone.
#[derive(Debug, Clone, Default)]
pub struct AssetsImportModalState<'a> {
    /// File name shown in the summary. `None` means no file was chosen.
    pub file_name: Option<&'a str>,
    /// Absolute or project-relative source path, when the host knows it.
    pub source_path: Option<&'a str>,
    pub file_size: Option<u64>,
    pub options: AssetsImportOptions,
    pub phase: AssetsImportPhase,
    /// Preview of the selected file. Models stay `Unavailable` until the
    /// backend provides one through `AssetPreviews::inject_model_preview`.
    pub preview: Option<PreviewState>,
    /// Importer error detail, already localized by the host.
    pub error: Option<&'a str>,
}

/// Content-driven height used by the host so the dialog is not clipped or
/// padded with dead space.
pub fn assets_import_modal_height(state: &AssetsImportModalState<'_>) -> f32 {
    let importing = matches!(state.phase, AssetsImportPhase::Importing { .. });
    let message = state.error.is_some()
        || matches!(
            state.phase,
            AssetsImportPhase::Failed | AssetsImportPhase::Completed
        );
    // 20 px padding + 26 px header + 206 px body + 34 px footer + three
    // 8 px gaps = 302. The progress block adds 58 px, a message row 22 px.
    match (importing, message) {
        (true, true) => 396.0,
        (true, false) => 372.0,
        (false, true) => 336.0,
        (false, false) => 312.0,
    }
}

/// Dimmed backdrop that turns outside clicks into a modal dismissal.
pub fn build_assets_import_backdrop_surface(palette: StudioUiPalette) -> UiSurface {
    let root = UiNode::new("assets.import-backdrop", UiNodeKind::Overlay)
        .with_class("assets-backdrop")
        .with_material(UiSurfaceMaterial::BackdropScrim)
        .with_layout(UiLayout::fill(UiFlow::None))
        .with_accessibility_role(UiAccessibilityRole::Generic)
        .with_accessibility_label_key("assets.import_title")
        .focusable()
        .with_event(UiEventBinding::command(
            UiEventKind::Click,
            "assets.import.cancel",
        ))
        .with_event(UiEventBinding::command(
            UiEventKind::KeyPress("escape".to_string()),
            "assets.import.cancel",
        ));
    overlay_surface("editor.assets.import-backdrop", palette, root)
}

/// Builds the import dialog. The host centers it in window coordinates, the
/// same way it presents the other Assets modals.
pub fn build_assets_import_modal_surface(
    palette: StudioUiPalette,
    state: &AssetsImportModalState<'_>,
) -> UiSurface {
    let tokens = palette.tokens();
    let mut root = UiNode::new("assets.import-modal", UiNodeKind::FloatingPanel)
        .with_class("assets-modal assets-import-modal")
        .with_material(UiSurfaceMaterial::Opaque)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 8.0,
            padding: UiSpacing::xy(12.0, 10.0),
            ..UiLayout::fixed(ASSETS_IMPORT_MODAL_WIDTH, 0.0)
                .with_height_mode(UiSizeMode::FitContent)
        })
        .with_style(UiStyle {
            fill: tokens.surface,
            border: tokens.border,
            text: tokens.text,
            border_width: 1.0,
            radius: 6.0,
            opacity: 1.0,
        })
        .with_accessibility_role(UiAccessibilityRole::Dialog)
        .with_accessibility_label_key("assets.import_title")
        .focusable()
        .with_event(UiEventBinding::command(
            UiEventKind::KeyPress("escape".to_string()),
            "assets.import.cancel",
        ))
        .with_child(header(palette));

    root = root.with_child(body(palette, state));
    if let Some(status) = progress_or_error(palette, state) {
        root = root.with_child(status);
    }
    root = root.with_child(footer(palette, state));

    overlay_surface("editor.assets.import-modal", palette, root)
}

fn header(palette: StudioUiPalette) -> UiNode {
    let tokens = palette.tokens();
    UiNode::new("assets.import-modal.header", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 8.0,
            ..UiLayout::fixed(0.0, 26.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(
            UiNode::new("assets.import-modal.title", UiNodeKind::Label)
                .with_text_key("assets.import_title")
                .with_text_style(UiTextStyle {
                    role: UiTextRole::PanelTitle,
                    size_px: 13.0,
                    line_height_px: 18.0,
                    weight: UiFontWeight::Bold,
                    color: tokens.text,
                    inherit_color: false,
                })
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_layout(UiLayout {
                    grow: 1.0,
                    ..UiLayout::fixed(0.0, 18.0).with_width_mode(UiSizeMode::Fill)
                }),
        )
        .with_child(
            UiNode::new("assets.import-modal.close", UiNodeKind::Button)
                .with_class("asset-action")
                .with_layout(UiLayout::fixed(22.0, 22.0))
                .with_icon(
                    UiIcon::new(UiIconId::Close)
                        .with_size(UiIconSize::Small)
                        .with_tint(tokens.text_muted),
                )
                .with_tooltip_key("app.close")
                .with_accessibility_label_key("app.close")
                .focusable()
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "assets.import.cancel",
                )),
        )
}

fn body(palette: StudioUiPalette, state: &AssetsImportModalState<'_>) -> UiNode {
    UiNode::new("assets.import-modal.body", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Start,
            gap: 14.0,
            ..UiLayout::fixed(0.0, 206.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(preview_column(palette, state))
        .with_child(import_form(palette, state))
}

fn preview_column(palette: StudioUiPalette, state: &AssetsImportModalState<'_>) -> UiNode {
    let tokens = palette.tokens();
    let Some(file_name) = state.file_name else {
        return UiNode::new("assets.import-modal.dropzone-column", UiNodeKind::Panel)
            .with_layout(UiLayout {
                flow: UiFlow::Column,
                align_items: UiAlign::Start,
                gap: 4.0,
                ..UiLayout::fixed(200.0, 206.0)
            })
            .with_child(drop_zone(palette));
    };
    let mut column =
        UiNode::new("assets.import-modal.file", UiNodeKind::Panel).with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Start,
            gap: 4.0,
            ..UiLayout::fixed(200.0, 206.0)
        });
    column = column.with_child(preview_tile(palette, state, file_name));
    column = column.with_child(
        UiNode::new("assets.import-modal.file.name", UiNodeKind::Label)
            .with_text_value(file_name)
            .with_text_style(UiTextStyle {
                role: UiTextRole::PanelTitle,
                size_px: 12.0,
                line_height_px: 16.0,
                weight: UiFontWeight::Bold,
                color: tokens.text,
                inherit_color: false,
            })
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fixed(0.0, 16.0).with_width_mode(UiSizeMode::Fill)),
    );
    let size = state
        .file_size
        .map(format_bytes)
        .unwrap_or_else(|| "—".to_string());
    let extension = file_extension(file_name);
    column = column.with_child(
        UiNode::new("assets.import-modal.file.meta", UiNodeKind::Label)
            .with_text_value(format!("{size} · {extension}"))
            .with_text_style(UiTextStyle {
                role: UiTextRole::Monospace,
                size_px: 10.0,
                line_height_px: 13.0,
                weight: UiFontWeight::Regular,
                color: tokens.text_muted,
                inherit_color: false,
            })
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fixed(0.0, 13.0).with_width_mode(UiSizeMode::Fill)),
    );
    column.with_child(
        UiNode::new("assets.import-modal.file.path", UiNodeKind::Label)
            .with_text_value(state.source_path.unwrap_or("—"))
            .with_text_style(UiTextStyle {
                role: UiTextRole::Monospace,
                size_px: 10.0,
                line_height_px: 13.0,
                weight: UiFontWeight::Regular,
                color: tokens.text_muted,
                inherit_color: false,
            })
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fixed(0.0, 13.0).with_width_mode(UiSizeMode::Fill)),
    )
}

fn preview_tile(
    palette: StudioUiPalette,
    state: &AssetsImportModalState<'_>,
    file_name: &str,
) -> UiNode {
    let tokens = palette.tokens();
    let (icon, extension) = import_format_meta(file_name);
    let mut tile = UiNode::new("assets.import-modal.preview", UiNodeKind::Button)
        .with_class("assets-import-preview")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Center,
            justify_content: UiJustify::Center,
            gap: 5.0,
            ..UiLayout::fixed(200.0, 150.0)
        })
        .with_style(UiStyle {
            fill: tokens.surface_alt,
            border: tokens.border,
            text: tokens.text,
            border_width: 1.0,
            radius: 5.0,
            opacity: 1.0,
        })
        .with_tooltip_key("assets.import.browse")
        .with_accessibility_label_key("assets.import.browse")
        .with_accessibility_role(UiAccessibilityRole::Button)
        .focusable()
        .with_event(UiEventBinding::command(
            UiEventKind::Click,
            "assets.import.browse",
        ));
    if let Some(PreviewState::Ready { key, .. }) = state.preview.as_ref() {
        let mut image = UiNode::new("assets.import-modal.preview.image", UiNodeKind::Label)
            .with_layout(UiLayout::fixed(188.0, 138.0));
        raf_ui::components::set_thumbnail_image(
            &mut image,
            key.clone(),
            raf_ui::UiImageFit::Contain,
            5.0,
        );
        return tile.with_child(image);
    }
    tile = tile
        .with_child(
            UiNode::new("assets.import-modal.preview.icon", UiNodeKind::Label)
                .with_icon(
                    UiIcon::new(icon)
                        .with_size(UiIconSize::Custom(40))
                        .with_tint(tokens.accent),
                )
                .with_layout(UiLayout::fixed(48.0, 48.0)),
        )
        .with_child(
            UiNode::new("assets.import-modal.preview.format", UiNodeKind::Label)
                .with_text_value(extension)
                .with_text_style(UiTextStyle {
                    role: UiTextRole::PanelTitle,
                    size_px: 13.0,
                    line_height_px: 16.0,
                    weight: UiFontWeight::Bold,
                    color: tokens.text_muted,
                    inherit_color: false,
                })
                .with_layout(UiLayout::fit_content()),
        );
    tile
}

fn import_format_meta(file_name: &str) -> (UiIconId, String) {
    let extension = file_extension(file_name);
    let icon = match extension.to_ascii_lowercase().as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "tga" => UiIconId::Eye,
        "glb" | "gltf" | "fbx" | "obj" | "stl" => UiIconId::Cube,
        "wav" | "mp3" | "ogg" | "flac" => UiIconId::Play,
        "rhai" | "rs" | "cpp" | "lua" | "py" => UiIconId::Script,
        _ => UiIconId::File,
    };
    (icon, extension)
}

fn file_extension(file_name: &str) -> String {
    file_name
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_uppercase())
        .filter(|extension| !extension.is_empty())
        .unwrap_or_else(|| "FILE".to_string())
}

fn drop_zone(palette: StudioUiPalette) -> UiNode {
    let tokens = palette.tokens();
    UiNode::new("assets.import-modal.dropzone", UiNodeKind::Button)
        .with_class("assets-import-dropzone")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Center,
            justify_content: UiJustify::Center,
            gap: 6.0,
            padding: UiSpacing::xy(12.0, 10.0),
            ..UiLayout::fixed(200.0, 150.0)
        })
        .with_style(UiStyle {
            fill: tokens.surface_alt,
            border: tokens.border,
            text: tokens.text,
            border_width: 1.0,
            radius: 5.0,
            opacity: 1.0,
        })
        .with_accessibility_role(UiAccessibilityRole::Button)
        .with_accessibility_label_key("app.drag_drop_hint")
        .with_tooltip_key("app.drag_drop_hint")
        .focusable()
        .with_event(UiEventBinding::command(
            UiEventKind::Click,
            "assets.import.browse",
        ))
        .with_event(UiEventBinding::command(
            UiEventKind::DragEnd,
            "assets.import.drop",
        ))
        .with_event(UiEventBinding::command(
            UiEventKind::KeyPress("enter".to_string()),
            "assets.import.browse",
        ))
        .with_child(
            UiNode::new("assets.import-modal.dropzone.icon", UiNodeKind::Label)
                .with_icon(
                    UiIcon::new(UiIconId::File)
                        .with_size(UiIconSize::Custom(34))
                        .with_tint(tokens.accent),
                )
                .with_layout(UiLayout::fixed(42.0, 42.0)),
        )
        .with_child(
            UiNode::new("assets.import-modal.dropzone.hint", UiNodeKind::Label)
                .with_text_key("app.drag_drop_hint")
                .with_text_style(UiTextStyle::body(tokens.text))
                .with_text_overflow(UiTextOverflow::Wrap)
                .with_layout(UiLayout::fixed(176.0, 30.0)),
        )
        .with_child(
            UiNode::new("assets.import-modal.dropzone.choose", UiNodeKind::Label)
                .with_text_key("app.import_choose_file")
                .with_text_style(UiTextStyle {
                    role: UiTextRole::Label,
                    size_px: 11.0,
                    line_height_px: 14.0,
                    weight: UiFontWeight::Medium,
                    color: tokens.accent,
                    inherit_color: false,
                })
                .with_layout(UiLayout::fixed(176.0, 16.0)),
        )
}

fn import_form(palette: StudioUiPalette, state: &AssetsImportModalState<'_>) -> UiNode {
    let tokens = palette.tokens();
    let mut form = UiNode::new("assets.import-modal.form", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            grow: 1.0,
            gap: 8.0,
            min_size: [0.0, 0.0],
            ..UiLayout::fixed(0.0, 206.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(
            UiNode::new("assets.import-modal.form.title", UiNodeKind::Label)
                .with_text_key("app.import_settings")
                .with_text_style(UiTextStyle::panel_title(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 14.0).with_width_mode(UiSizeMode::Fill)),
        );
    let name_group = UiNode::new("assets.import-modal.form.name-group", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            ..UiLayout::fixed(0.0, 48.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(
            UiNode::new("assets.import-modal.form.name-label", UiNodeKind::Label)
                .with_text_key("app.name")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 14.0).with_width_mode(UiSizeMode::Fill)),
        )
        .with_child(
            UiNode::text_input(
                ASSETS_IMPORT_NAME_ID,
                UiTextInput {
                    value_key: ASSETS_IMPORT_NAME_ID.to_string(),
                    placeholder_key: Some("app.name".to_string()),
                    max_length: 120,
                    multiline: false,
                    password: false,
                    submit_command: Some("assets.import.confirm".to_string()),
                },
            )
            .with_class("asset-script-name")
            .with_accessibility_label_key("app.name")
            .with_layout(UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill))
            .with_event(UiEventBinding::command(
                UiEventKind::KeyPress("escape".to_string()),
                "assets.import.cancel",
            )),
        );
    form = form.with_child(name_group);
    form = form.with_child(
        UiNode::new("assets.import-modal.form.scale-row", UiNodeKind::Panel)
            .with_layout(UiLayout {
                flow: UiFlow::Row,
                align_items: UiAlign::Center,
                gap: 8.0,
                ..UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill)
            })
            .with_child(
                UiNode::new("assets.import-modal.form.scale-label", UiNodeKind::Label)
                    .with_text_key("app.scale")
                    .with_text_style(UiTextStyle::body(tokens.text_muted))
                    .with_layout(UiLayout::fixed(52.0, 16.0)),
            )
            .with_child(
                UiNode::range(
                    "assets.import.scale",
                    UiRange::new(
                        "assets.import.scale",
                        state.options.scale,
                        0.01,
                        100.0,
                        0.01,
                    ),
                )
                .with_class("inspector-range")
                .with_layout(UiLayout {
                    grow: 1.0,
                    min_size: [96.0, 24.0],
                    ..UiLayout::fixed(0.0, 24.0)
                }),
            )
            .with_child(
                UiNode::new("assets.import-modal.form.scale-value", UiNodeKind::Label)
                    .with_text_value(format!("{:.2}×", state.options.scale))
                    .with_text_style(UiTextStyle::button(tokens.text_muted))
                    .with_layout(UiLayout::fixed(52.0, 24.0).with_text_safe_area(true)),
            ),
    );
    let toggles = UiNode::new("assets.import-modal.form.toggles", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            ..UiLayout::fixed(0.0, 92.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(toggle_row(
            palette,
            "assets.import-modal.options.recenter",
            "app.reset_transform",
            "assets.import.recenter",
            state.options.recenter,
        ))
        .with_child(toggle_row(
            palette,
            "assets.import-modal.options.collider",
            "app.collider",
            "assets.import.collider",
            state.options.generate_collider,
        ))
        .with_child(toggle_row(
            palette,
            "assets.import-modal.options.textures",
            "app.base_color_texture",
            "assets.import.textures",
            state.options.import_textures,
        ));
    form = form.with_child(toggles);
    form
}

fn toggle_row(
    palette: StudioUiPalette,
    id: &str,
    label_key: &str,
    value_key: &str,
    value: bool,
) -> UiNode {
    let tokens = palette.tokens();
    UiNode::new(id, UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 8.0,
            ..UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(
            UiNode::new(format!("{id}.label"), UiNodeKind::Label)
                .with_text_key(label_key)
                .with_text_style(UiTextStyle::body(tokens.text))
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_layout(UiLayout {
                    grow: 1.0,
                    ..UiLayout::fixed(0.0, 16.0).with_width_mode(UiSizeMode::Fill)
                }),
        )
        .with_child(
            UiNode::toggle(value_key, UiToggle::new(value_key, value))
                .with_class("inspector-toggle")
                .with_layout(UiLayout::fixed(36.0, 24.0))
                .focusable()
                .with_event(UiEventBinding {
                    event: UiEventKind::Click,
                    action: UiAction::SetToggle {
                        key: value_key.to_string(),
                        value: !value,
                    },
                })
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    value_key.to_string(),
                )),
        )
}

fn progress_or_error(
    palette: StudioUiPalette,
    state: &AssetsImportModalState<'_>,
) -> Option<UiNode> {
    let tokens = palette.tokens();
    let progress = match state.phase {
        AssetsImportPhase::Importing { progress } => {
            let progress = if progress.is_finite() {
                progress.clamp(0.0, 1.0)
            } else {
                0.0
            };
            Some(
                UiNode::new("assets.import-modal.progress", UiNodeKind::Panel)
                    .with_layout(UiLayout {
                        flow: UiFlow::Column,
                        gap: 3.0,
                        ..UiLayout::fixed(0.0, 0.0)
                            .with_width_mode(UiSizeMode::Fill)
                            .with_height_mode(UiSizeMode::FitContent)
                    })
                    .with_child(
                        UiNode::new("assets.import-modal.progress.label", UiNodeKind::Label)
                            .with_text_key("app.assets.import_requested")
                            .with_text_style(UiTextStyle::body(tokens.info))
                            .with_layout(UiLayout::fit_content()),
                    )
                    .with_child(
                        UiNode::range(
                            "assets.import.progress",
                            UiRange::new(
                                "assets.import.progress",
                                progress * 100.0,
                                0.0,
                                100.0,
                                1.0,
                            ),
                        )
                        .with_layout(UiLayout::fixed(0.0, 20.0).with_width_mode(UiSizeMode::Fill))
                        .disabled(true),
                    )
                    .with_child(
                        UiNode::new("assets.import-modal.progress.value", UiNodeKind::Label)
                            .with_text_value(format!("{:.0}%", progress * 100.0))
                            .with_text_style(UiTextStyle::body(tokens.text_muted))
                            .with_layout(UiLayout::fit_content()),
                    ),
            )
        }
        _ => None,
    };
    let error = match state.error {
        Some(detail) => Some(status_line(
            palette,
            "assets.import-modal.error",
            UiIconId::Error,
            "app.error",
            tokens.danger,
            Some(detail),
        )),
        None if state.phase == AssetsImportPhase::Failed => Some(status_line(
            palette,
            "assets.import-modal.error",
            UiIconId::Error,
            "app.error",
            tokens.danger,
            None,
        )),
        None => None,
    };
    match (progress, error) {
        (Some(progress), Some(error)) => Some(
            UiNode::new("assets.import-modal.status", UiNodeKind::Panel)
                .with_layout(UiLayout {
                    flow: UiFlow::Column,
                    gap: 3.0,
                    ..UiLayout::fixed(0.0, 0.0)
                        .with_width_mode(UiSizeMode::Fill)
                        .with_height_mode(UiSizeMode::FitContent)
                })
                .with_child(progress)
                .with_child(error),
        ),
        (Some(progress), None) => Some(progress),
        (None, Some(error)) => Some(error),
        (None, None) if state.phase == AssetsImportPhase::Completed => Some(status_line(
            palette,
            "assets.import-modal.completed",
            UiIconId::Success,
            "app.assets.imported",
            tokens.positive,
            None,
        )),
        (None, None) => None,
    }
}

fn status_line(
    palette: StudioUiPalette,
    id: &str,
    icon: UiIconId,
    label_key: &str,
    tint: [u8; 4],
    detail: Option<&str>,
) -> UiNode {
    let mut line = UiNode::new(id, UiNodeKind::Panel)
        .with_class("assets-status-line")
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 6.0,
            padding: UiSpacing::xy(8.0, 3.0),
            ..UiLayout::fixed(0.0, 0.0)
                .with_width_mode(UiSizeMode::Fill)
                .with_height_mode(UiSizeMode::FitContent)
        })
        .with_icon(
            UiIcon::new(icon)
                .with_size(UiIconSize::Small)
                .with_tint(tint),
        )
        .with_child(
            UiNode::new(format!("{id}.label"), UiNodeKind::Label)
                .with_text_key(label_key)
                .with_text_style(UiTextStyle::body(tint))
                .with_layout(UiLayout::fit_content()),
        );
    if let Some(detail) = detail {
        line = line.with_child(
            UiNode::new(format!("{id}.detail"), UiNodeKind::Label)
                .with_text_value(detail)
                .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_layout(UiLayout {
                    grow: 1.0,
                    ..UiLayout::fixed(0.0, 14.0).with_width_mode(UiSizeMode::Fill)
                }),
        );
    }
    line
}

fn footer(palette: StudioUiPalette, state: &AssetsImportModalState<'_>) -> UiNode {
    let tokens = palette.tokens();
    let importing = matches!(state.phase, AssetsImportPhase::Importing { .. });
    UiNode::new("assets.import-modal.footer", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            justify_content: UiJustify::End,
            gap: 6.0,
            padding: UiSpacing::xy(0.0, 4.0),
            ..UiLayout::fixed(0.0, 34.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(
            UiNode::new("assets.import-modal.footer.spacer", UiNodeKind::Panel).with_layout(
                UiLayout {
                    grow: 1.0,
                    ..UiLayout::fixed(0.0, 1.0).with_width_mode(UiSizeMode::Fill)
                },
            ),
        )
        .with_child(
            UiNode::new("assets.import-modal.footer.cancel", UiNodeKind::Button)
                .with_class("asset-script-cancel")
                .with_text_key("app.cancel")
                .with_text_style(UiTextStyle::button(tokens.text_muted))
                .with_layout(UiLayout::fixed(86.0, 26.0))
                .focusable()
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "assets.import.cancel",
                ))
                .with_event(UiEventBinding::command(
                    UiEventKind::KeyPress("escape".to_string()),
                    "assets.import.cancel",
                )),
        )
        .with_child(
            UiNode::new("assets.import-modal.footer.confirm", UiNodeKind::Button)
                .with_class("assets-modal-confirm")
                .with_text_key("electronics.footprint.import_file")
                .with_layout(UiLayout::fixed(104.0, 26.0))
                .disabled(state.file_name.is_none() || importing)
                .focusable()
                .with_event(UiEventBinding::command(
                    UiEventKind::Click,
                    "assets.import.confirm",
                ))
                .with_event(UiEventBinding::command(
                    UiEventKind::KeyPress("enter".to_string()),
                    "assets.import.confirm",
                )),
        )
}

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let bytes = bytes as f64;
    if bytes >= GB {
        format!("{:.1} GB", bytes / GB)
    } else if bytes >= MB {
        format!("{:.1} MB", bytes / MB)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes / KB)
    } else {
        format!("{} B", bytes as u64)
    }
}
