//! World Environment bake section.
//!
//! The baked lighting authoring lives inside the World Environment lighting
//! context: the navigation lists it as one more section and the Properties
//! panel presents its settings. There is no duplicate panel in the bottom
//! dock.
//!
//! The section shows real worker progress and the last successful bake
//! summary. It never derives a fake percentage and it never traces on the UI
//! thread.

use raf_core::i18n::t;
use raf_core::Language;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAlign, UiEventBinding, UiEventKind, UiFlow, UiIcon, UiIconId, UiLayout,
    UiNode, UiNodeKind, UiSizeMode, UiSpacing, UiStyle, UiTextInput, UiTextOverflow, UiTextStyle,
    UiToggle,
};

use crate::commands::lighting_bake::LightingBakeQuality;
use crate::lighting_bake_authoring::LightingBakeRuntimeView;
use crate::lighting_bake_job::{LightingBakeJobStatus, LightingBakePhase};

/// Local drafts plus the latest runtime projection.
#[derive(Clone, Debug)]
pub struct LightingBakePanelHost {
    reference: String,
    reference_dirty: bool,
    scene: String,
    scene_dirty: bool,
    quality: LightingBakeQuality,
    rays: u32,
    page_size: u32,
    dry_run: bool,
    pub(crate) hardware_rays: bool,
    overwrite: bool,
    runtime: LightingBakeRuntimeView,
}

impl Default for LightingBakePanelHost {
    fn default() -> Self {
        let quality = LightingBakeQuality::Medium;
        let settings = quality.settings();
        Self {
            reference: crate::lighting_bake_authoring::DEFAULT_LIGHTING_BAKE_REFERENCE.to_string(),
            reference_dirty: false,
            scene: String::new(),
            scene_dirty: false,
            quality,
            rays: settings.rays,
            page_size: settings.atlas_page_size,
            dry_run: false,
            hardware_rays: false,
            overwrite: false,
            runtime: LightingBakeRuntimeView::default(),
        }
    }
}

impl LightingBakePanelHost {
    pub fn reference(&self) -> &str {
        &self.reference
    }

    pub fn set_reference(&mut self, reference: impl Into<String>) {
        self.reference = reference.into();
        self.reference_dirty = true;
    }

    pub fn scene(&self) -> &str {
        &self.scene
    }

    pub fn set_scene(&mut self, scene: impl Into<String>) {
        self.scene = scene.into();
        self.scene_dirty = true;
    }

    pub fn quality(&self) -> LightingBakeQuality {
        self.quality
    }

    pub fn set_quality(&mut self, quality: LightingBakeQuality) -> bool {
        if self.quality == quality {
            return false;
        }
        self.quality = quality;
        let settings = quality.settings();
        self.rays = settings.rays;
        self.page_size = settings.atlas_page_size;
        true
    }

    pub fn rays(&self) -> u32 {
        self.rays
    }

    pub fn set_rays(&mut self, rays: u32) -> bool {
        if self.rays == rays {
            return false;
        }
        self.rays = rays;
        true
    }

    pub fn page_size(&self) -> u32 {
        self.page_size
    }

    pub fn set_page_size(&mut self, page_size: u32) -> bool {
        if self.page_size == page_size {
            return false;
        }
        self.page_size = page_size;
        true
    }

    pub fn dry_run(&self) -> bool {
        self.dry_run
    }

    pub fn set_dry_run(&mut self, value: bool) -> bool {
        if self.dry_run == value {
            return false;
        }
        self.dry_run = value;
        true
    }

    pub fn overwrite(&self) -> bool {
        self.overwrite
    }

    pub fn set_overwrite(&mut self, value: bool) -> bool {
        if self.overwrite == value {
            return false;
        }
        self.overwrite = value;
        true
    }

    pub fn runtime(&self) -> &LightingBakeRuntimeView {
        &self.runtime
    }

    pub fn apply_runtime(&mut self, view: LightingBakeRuntimeView) -> bool {
        let changed = self.runtime != view;
        if changed {
            self.runtime = view;
        }
        changed
    }
}

/// Locale keys used by the bake section.
pub const LIGHTING_BAKE_LOCALE_KEYS: &[&str] = &[
    "lighting.bake.tab",
    "lighting.bake.scope",
    "lighting.bake.scope_note",
    "lighting.bake.path",
    "lighting.bake.path_hint",
    "lighting.bake.scene",
    "lighting.bake.scene_hint",
    "lighting.bake.quality",
    "lighting.bake.quality.low",
    "lighting.bake.quality.medium",
    "lighting.bake.quality.high",
    "lighting.bake.rays",
    "lighting.bake.page_size",
    "lighting.bake.run",
    "lighting.bake.cancel",
    "lighting.bake.refresh",
    "lighting.bake.dry_run",
    "lighting.bake.overwrite",
    "lighting.bake.status.idle",
    "lighting.bake.status.running",
    "lighting.bake.status.success",
    "lighting.bake.status.error",
    "lighting.bake.status.cancelled",
    "lighting.bake.phase.queued",
    "lighting.bake.phase.collecting",
    "lighting.bake.phase.bvh",
    "lighting.bake.phase.packing",
    "lighting.bake.phase.rasterizing",
    "lighting.bake.phase.encoding",
    "lighting.bake.phase.probing",
    "lighting.bake.phase.writing",
    "lighting.bake.phase.finalizing",
    "lighting.bake.progress",
    "lighting.bake.elapsed",
    "lighting.bake.output",
    "lighting.bake.pages",
    "lighting.bake.probes",
    "lighting.bake.nodes",
    "lighting.bake.bytes",
    "lighting.bake.hash",
    "lighting.bake.warnings",
    "lighting.bake.diagnostics",
    "lighting.bake.fallbacks",
    "lighting.bake.renderer_active",
    "lighting.bake.renderer_none",
    "lighting.bake.ab_gap",
    "lighting.bake.no_project",
    "lighting.bake.no_output",
    "lighting.bake.error.label",
    "lighting.bake.error.none",
    "lighting.bake.path_required",
];

/// Builds the bake body inserted in the World Environment inspector.
pub fn build_lighting_bake_section(
    palette: StudioUiPalette,
    host: &LightingBakePanelHost,
    width: f32,
    language: Language,
) -> UiNode {
    let mut root = UiNode::new("lighting.bake.section", UiNodeKind::Panel).with_layout(UiLayout {
        flow: UiFlow::Column,
        align_items: UiAlign::Stretch,
        gap: 6.0,
        ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
    });
    root = root.with_child(scope_note(palette, language));
    root = root.with_child(input_section(palette, host, width, language));
    root = root.with_child(status_section(palette, host, language));
    root = root.with_child(output_section(palette, host, language));
    root = root.with_child(diagnostics_section(palette, host, language));
    root.with_child(error_line(palette, host, language))
}

fn scope_note(palette: StudioUiPalette, language: Language) -> UiNode {
    let tokens = palette.tokens();
    let mut note = UiNode::new("lighting.bake.scope", UiNodeKind::Panel)
        .with_class("lighting-bake-scope")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Stretch,
            gap: 2.0,
            padding: UiSpacing::xy(8.0, 6.0),
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_style(UiStyle {
            fill: tokens.surface_alt,
            border: tokens.border,
            text: tokens.text,
            border_width: 1.0,
            radius: 5.0,
            opacity: 1.0,
        });
    note = note.with_child(
        UiNode::new("lighting.bake.scope.title", UiNodeKind::Label)
            .with_text_key("lighting.bake.scope")
            .with_text_style(UiTextStyle::panel_title(tokens.text))
            .with_layout(UiLayout::fixed(0.0, 20.0).with_width_mode(UiSizeMode::Fill)),
    );
    note.with_child(
        UiNode::new("lighting.bake.scope.note", UiNodeKind::Label)
            .with_text_key("lighting.bake.scope_note")
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fit_content().with_width_mode(UiSizeMode::Fill))
            .with_tooltip_value(t("lighting.bake.scope_note", language)),
    )
}

fn input_section(
    palette: StudioUiPalette,
    host: &LightingBakePanelHost,
    width: f32,
    language: Language,
) -> UiNode {
    let tokens = palette.tokens();
    let mut section = column("lighting.bake.input");
    let mut path_row = row("lighting.bake.path-row", 28.0);
    path_row = path_row.with_child(label(
        palette,
        "lighting.bake.path.label",
        "lighting.bake.path",
        96.0,
    ));
    path_row = path_row.with_child(
        UiNode::text_input(
            "lighting.bake.path",
            UiTextInput {
                value_key: "lighting.bake.path".to_string(),
                placeholder_key: Some("lighting.bake.path_hint".to_string()),
                max_length: 512,
                multiline: false,
                password: false,
                submit_command: Some("lighting.bake.panel.run".to_string()),
            },
        )
        .with_text_value(host.reference().to_string())
        .with_text_style(UiTextStyle::body(tokens.text))
        .with_layout(
            UiLayout::fixed(0.0, 26.0)
                .fill_width()
                .grow(1.0)
                .with_text_safe_area(true),
        )
        .with_tooltip_key("lighting.bake.path_hint")
        .with_accessibility_label_key("lighting.bake.path")
        .focusable(),
    );
    section = section.with_child(path_row);

    let mut scene_row = row("lighting.bake.scene-row", 28.0);
    scene_row = scene_row.with_child(label(
        palette,
        "lighting.bake.scene.label",
        "lighting.bake.scene",
        96.0,
    ));
    scene_row = scene_row.with_child(
        UiNode::text_input(
            "lighting.bake.scene",
            UiTextInput {
                value_key: "lighting.bake.scene".to_string(),
                placeholder_key: Some("lighting.bake.scene_hint".to_string()),
                max_length: 128,
                multiline: false,
                password: false,
                submit_command: None,
            },
        )
        .with_text_value(host.scene().to_string())
        .with_text_style(UiTextStyle::body(tokens.text))
        .with_layout(
            UiLayout::fixed(0.0, 26.0)
                .fill_width()
                .grow(1.0)
                .with_text_safe_area(true),
        )
        .with_tooltip_key("lighting.bake.scene_hint")
        .with_accessibility_label_key("lighting.bake.scene")
        .focusable(),
    );
    section = section.with_child(scene_row);

    let mut quality_row = row("lighting.bake.quality-row", 28.0);
    quality_row = quality_row.with_child(label(
        palette,
        "lighting.bake.quality.label",
        "lighting.bake.quality",
        96.0,
    ));
    for quality in LightingBakeQuality::ALL {
        quality_row = quality_row.with_child(action_button(
            palette,
            format!("lighting.bake.quality.{}", quality.slug()),
            &format!("lighting.bake.quality.{}", quality.slug()),
            &format!("lighting.bake.panel.quality.{}", quality.slug()),
            host.quality() == quality,
            ((width - 136.) / 3.).clamp(52., 84.),
        ));
    }
    section = section.with_child(quality_row);

    let mut numeric = row("lighting.bake.numeric", 44.0);
    numeric = numeric
        .with_child(number_field(
            palette,
            "lighting.bake.rays",
            "lighting.bake.rays",
            &host.rays().to_string(),
            96.0,
        ))
        .with_child(number_field(
            palette,
            "lighting.bake.page_size",
            "lighting.bake.page_size",
            &host.page_size().to_string(),
            96.0,
        ));
    section = section.with_child(numeric);

    let mut actions = row("lighting.bake.actions", 28.0);
    actions = actions
        .with_child(action_button(
            palette,
            "lighting.bake.run",
            "lighting.bake.run",
            "lighting.bake.panel.run",
            !host.runtime().project_open || host.runtime().status == LightingBakeJobStatus::Running,
            78.0,
        ))
        .with_child(action_button(
            palette,
            "lighting.bake.cancel",
            "lighting.bake.cancel",
            "lighting.bake.panel.cancel",
            host.runtime().status != LightingBakeJobStatus::Running,
            78.0,
        ))
        .with_child(action_button(
            palette,
            "lighting.bake.refresh",
            "lighting.bake.refresh",
            "lighting.bake.panel.refresh",
            false,
            78.0,
        ));
    let switches = row("lighting.bake.switches", 28.)
        .with_child(
            UiNode::toggle(
                "lighting.bake.dry-run",
                UiToggle::new("lighting.bake.dry-run", host.dry_run()),
            )
            .with_class("lighting-bake-toggle")
            .with_text_key("lighting.bake.dry_run")
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_layout(UiLayout::fixed(96.0, 24.0).with_text_safe_area(true))
            .with_accessibility_label_key("lighting.bake.dry_run"),
        )
        .with_child(
            UiNode::toggle(
                "lighting.bake.overwrite",
                UiToggle::new("lighting.bake.overwrite", host.overwrite()),
            )
            .with_class("lighting-bake-toggle")
            .with_text_key("lighting.bake.overwrite")
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_layout(UiLayout::fixed(96.0, 24.0).with_text_safe_area(true))
            .with_accessibility_label_key("lighting.bake.overwrite"),
        );
    let accel_key = "commands.lighting.bake.hardware_rays";
    let hardware = row("lighting.bake.hardware-row", 80.)
        .with_child(UiNode::toggle(
            "lighting.bake.hardware-rays",
            UiToggle::new("lighting.bake.hardware-rays", host.hardware_rays),
        )
        .with_class("lighting-bake-toggle")
        .with_layout(UiLayout::fixed(32., 26.))
        .with_accessibility_label_key(accel_key)
        .disabled(host.runtime().status == LightingBakeJobStatus::Running))
        .with_child(UiNode::new("lighting.bake.hardware-label", UiNodeKind::Label)
            .with_text_key(accel_key)
            .with_tooltip_key(accel_key)
            .with_text_overflow(UiTextOverflow::Wrap)
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_layout(UiLayout::fixed(0., 78.).fill_width().grow(1.)));
    section = section.with_child(switches).with_child(hardware).with_child(actions);
    let _ = language;
    section
}

fn status_section(
    palette: StudioUiPalette,
    host: &LightingBakePanelHost,
    language: Language,
) -> UiNode {
    let tokens = palette.tokens();
    let runtime = host.runtime();
    let mut section = column("lighting.bake.status");
    let mut status_row = row("lighting.bake.status.row", 22.0);
    status_row = status_row.with_child(
        UiNode::new("lighting.bake.status.label", UiNodeKind::Label)
            .with_text_value(t(status_key(runtime.status), language))
            .with_text_style(UiTextStyle::button(status_color(runtime.status, tokens)))
            .with_layout(UiLayout::fixed(84.0, 20.0).with_text_safe_area(true)),
    );
    if runtime.status == LightingBakeJobStatus::Running {
        status_row = status_row
            .with_child(
                UiNode::new("lighting.bake.status.phase", UiNodeKind::Label)
                    .with_text_value(t(phase_key(runtime.phase), language))
                    .with_text_style(UiTextStyle::body(tokens.text_muted))
                    .with_layout(UiLayout::fixed(96.0, 20.0)),
            )
            .with_child(
                UiNode::new("lighting.bake.status.progress", UiNodeKind::Label)
                    .with_text_value(format!(
                        "{} {:.0}% ({}/{})",
                        t("lighting.bake.progress", language),
                        runtime.progress * 100.0,
                        runtime.completed,
                        runtime.total
                    ))
                    .with_text_style(UiTextStyle::body(tokens.text_muted))
                    .with_layout(UiLayout::fixed(0.0, 20.0).fill_width().grow(1.0)),
            );
    } else if runtime.elapsed_ms > 0 {
        status_row = status_row.with_child(
            UiNode::new("lighting.bake.status.elapsed", UiNodeKind::Label)
                .with_text_value(format!(
                    "{} {}",
                    t("lighting.bake.elapsed", language),
                    format_elapsed(runtime.elapsed_ms)
                ))
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 20.0).fill_width().grow(1.0)),
        );
    }
    section = section.with_child(status_row);
    if !runtime.project_open {
        section = section.with_child(
            UiNode::new("lighting.bake.no-project", UiNodeKind::Label)
                .with_text_key("lighting.bake.no_project")
                .with_text_style(UiTextStyle::body(tokens.warning))
                .with_layout(UiLayout::fit_content().fill_width()),
        );
    }
    section
}

fn output_section(
    palette: StudioUiPalette,
    host: &LightingBakePanelHost,
    language: Language,
) -> UiNode {
    let tokens = palette.tokens();
    let runtime = host.runtime();
    let mut section = column("lighting.bake.output");
    section = section.with_child(
        UiNode::new("lighting.bake.output.title", UiNodeKind::Label)
            .with_text_key("lighting.bake.output")
            .with_text_style(UiTextStyle::panel_title(tokens.text))
            .with_layout(UiLayout::fixed(0.0, 20.0).fill_width()),
    );
    let Some(summary) = runtime.summary.as_ref() else {
        return section.with_child(
            UiNode::new("lighting.bake.output.empty", UiNodeKind::Label)
                .with_text_key("lighting.bake.no_output")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
        );
    };
    section = section.with_child(
        UiNode::new("lighting.bake.output.path", UiNodeKind::Label)
            .with_text_value(summary.reference.clone())
            .with_text_style(UiTextStyle::body(tokens.text))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fixed(0.0, 18.0).fill_width())
            .with_tooltip_value(summary.reference.clone()),
    );
    section = section.with_child(
        UiNode::new("lighting.bake.output.stats", UiNodeKind::Label)
            .with_text_value(format!(
                "{}: {}   {}: {}   {}: {}",
                t("lighting.bake.pages", language),
                summary.pages,
                t("lighting.bake.probes", language),
                summary.probes,
                t("lighting.bake.nodes", language),
                summary.nodes
            ))
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
    );
    section = section.with_child(
        UiNode::new("lighting.bake.output.bytes", UiNodeKind::Label)
            .with_text_value(format!(
                "{}: {}   {}: {}",
                t("lighting.bake.bytes", language),
                summary.bytes,
                t("lighting.bake.hash", language),
                summary.input_hash
            ))
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
    );
    if !runtime.warnings.is_empty() {
        section = section.with_child(
            UiNode::new("lighting.bake.output.warnings", UiNodeKind::Label)
                .with_text_key("lighting.bake.warnings")
                .with_text_style(UiTextStyle::body(tokens.warning))
                .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
        );
        for (index, warning) in runtime.warnings.iter().take(6).enumerate() {
            section = section.with_child(
                UiNode::new(
                    format!("lighting.bake.output.warning.{index}"),
                    UiNodeKind::Label,
                )
                .with_text_value(warning.clone())
                .with_text_style(UiTextStyle::body(tokens.warning))
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
            );
        }
    }
    section
}

fn diagnostics_section(
    palette: StudioUiPalette,
    host: &LightingBakePanelHost,
    language: Language,
) -> UiNode {
    let tokens = palette.tokens();
    let runtime = host.runtime();
    let mut section = column("lighting.bake.diagnostics");
    section = section.with_child(
        UiNode::new("lighting.bake.diagnostics.title", UiNodeKind::Label)
            .with_text_key("lighting.bake.diagnostics")
            .with_text_style(UiTextStyle::panel_title(tokens.text))
            .with_layout(UiLayout::fixed(0.0, 20.0).fill_width()),
    );
    let renderer = if runtime.renderer.active.is_some() {
        t("lighting.bake.renderer_active", language)
    } else {
        t("lighting.bake.renderer_none", language)
    };
    section = section.with_child(
        UiNode::new("lighting.bake.diagnostics.active", UiNodeKind::Label)
            .with_text_value(renderer)
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
    );
    section = section.with_child(
        UiNode::new("lighting.bake.diagnostics.fallbacks", UiNodeKind::Label)
            .with_text_value(format!(
                "{}: {}   {}: {}",
                t("lighting.bake.fallbacks", language),
                runtime.renderer.fallbacks,
                t("lighting.bake.probes", language),
                runtime.renderer.probes
            ))
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
    );
    section = section.with_child(
        UiNode::new("lighting.bake.ab-gap", UiNodeKind::Label)
            .with_text_key("lighting.bake.ab_gap")
            .with_text_style(UiTextStyle::body(tokens.warning))
            .with_layout(UiLayout::fit_content().fill_width()),
    );
    for (index, message) in runtime.renderer.messages.iter().take(4).enumerate() {
        section = section.with_child(
            UiNode::new(
                format!("lighting.bake.diagnostics.message.{index}"),
                UiNodeKind::Label,
            )
            .with_text_value(message.clone())
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
        );
    }
    section
}

fn error_line(
    palette: StudioUiPalette,
    host: &LightingBakePanelHost,
    language: Language,
) -> UiNode {
    let tokens = palette.tokens();
    UiNode::new("lighting.bake.error", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 6.0,
            ..UiLayout::fixed(0.0, 20.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(
            UiNode::new("lighting.bake.error.label", UiNodeKind::Label)
                .with_text_key("lighting.bake.error.label")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(72.0, 18.0)),
        )
        .with_child(
            UiNode::new("lighting.bake.error.value", UiNodeKind::Label)
                .with_text_value(
                    host.runtime()
                        .error
                        .clone()
                        .unwrap_or_else(|| t("lighting.bake.error.none", language)),
                )
                .with_text_style(UiTextStyle::body(if host.runtime().error.is_some() {
                    tokens.danger
                } else {
                    tokens.text_muted
                }))
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_layout(UiLayout::fixed(0.0, 18.0).fill_width().grow(1.0))
                .with_tooltip_value(host.runtime().error.clone().unwrap_or_default()),
        )
}

fn column(id: &str) -> UiNode {
    UiNode::new(id, UiNodeKind::Panel).with_layout(UiLayout {
        flow: UiFlow::Column,
        align_items: UiAlign::Stretch,
        gap: 5.0,
        ..UiLayout::fit_content().fill_width()
    })
}

fn row(id: &str, height: f32) -> UiNode {
    UiNode::new(id, UiNodeKind::Panel).with_layout(UiLayout {
        flow: UiFlow::Row,
        align_items: UiAlign::Center,
        gap: 6.0,
        ..UiLayout::fixed(0.0, height).with_width_mode(UiSizeMode::Fill)
    })
}

fn label(palette: StudioUiPalette, id: &str, key: &str, width: f32) -> UiNode {
    UiNode::new(id, UiNodeKind::Label)
        .with_text_key(key)
        .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
        .with_layout(UiLayout::fixed(width, 22.0))
}

fn number_field(palette: StudioUiPalette, id: &str, key: &str, value: &str, width: f32) -> UiNode {
    let tokens = palette.tokens();
    let mut field = UiNode::new(format!("{id}.field"), UiNodeKind::Panel).with_layout(UiLayout {
        flow: UiFlow::Column,
        gap: 1.0,
        ..if width > 0.0 {
            UiLayout::fixed(width, 40.0)
        } else {
            UiLayout::fixed(0.0, 40.0).fill_width()
        }
    });
    field = field.with_child(label(palette, &format!("{id}.label"), key, width));
    field = field.with_child(
        UiNode::text_input(
            id,
            UiTextInput {
                value_key: id.to_string(),
                placeholder_key: None,
                max_length: 64,
                multiline: false,
                password: false,
                submit_command: None,
            },
        )
        .with_text_value(value.to_string())
        .with_text_style(UiTextStyle::body(tokens.text))
        .with_layout(
            UiLayout::fixed(0.0, 22.0)
                .fill_width()
                .with_text_safe_area(true),
        )
        .with_accessibility_label_key(key)
        .focusable(),
    );
    field
}

fn action_button(
    palette: StudioUiPalette,
    id: impl Into<String>,
    label_key: &str,
    command: impl Into<String>,
    disabled: bool,
    width: f32,
) -> UiNode {
    let tokens = palette.tokens();
    UiNode::new(id, UiNodeKind::Button)
        .with_class("lighting-action")
        .with_layout(UiLayout::fixed(width, 26.0).with_text_safe_area(true))
        .with_text_key(label_key)
        .with_text_style(UiTextStyle::button(tokens.text))
        .with_tooltip_key(label_key)
        .with_accessibility_label_key(label_key)
        .focusable()
        .disabled(disabled)
        .with_event(UiEventBinding::command(UiEventKind::Click, command))
}

fn status_key(status: LightingBakeJobStatus) -> &'static str {
    match status {
        LightingBakeJobStatus::Idle => "lighting.bake.status.idle",
        LightingBakeJobStatus::Running => "lighting.bake.status.running",
        LightingBakeJobStatus::Success => "lighting.bake.status.success",
        LightingBakeJobStatus::Error => "lighting.bake.status.error",
        LightingBakeJobStatus::Cancelled => "lighting.bake.status.cancelled",
    }
}

fn phase_key(phase: LightingBakePhase) -> &'static str {
    match phase {
        LightingBakePhase::Idle => "lighting.bake.status.idle",
        LightingBakePhase::Queued => "lighting.bake.phase.queued",
        LightingBakePhase::Collecting => "lighting.bake.phase.collecting",
        LightingBakePhase::BuildingBvh => "lighting.bake.phase.bvh",
        LightingBakePhase::Packing => "lighting.bake.phase.packing",
        LightingBakePhase::Rasterizing => "lighting.bake.phase.rasterizing",
        LightingBakePhase::Encoding => "lighting.bake.phase.encoding",
        LightingBakePhase::Probing => "lighting.bake.phase.probing",
        LightingBakePhase::Writing => "lighting.bake.phase.writing",
        LightingBakePhase::Finalizing => "lighting.bake.phase.finalizing",
    }
}

fn status_color(status: LightingBakeJobStatus, tokens: raf_ui::UiTokens) -> [u8; 4] {
    match status {
        LightingBakeJobStatus::Idle => tokens.text_muted,
        LightingBakeJobStatus::Running => tokens.warning,
        LightingBakeJobStatus::Success => tokens.positive,
        LightingBakeJobStatus::Error => tokens.danger,
        LightingBakeJobStatus::Cancelled => tokens.text_muted,
    }
}

fn format_elapsed(elapsed_ms: u64) -> String {
    if elapsed_ms < 1000 {
        format!("{elapsed_ms} ms")
    } else {
        format!("{:.2} s", elapsed_ms as f32 / 1000.0)
    }
}
