//! Retained RafUI document for the Navigation panel.
//!
//! The panel is a pure projection of [`NavigationRuntimeView`] plus local
//! draft text. All bake/load work is submitted as a typed action; the surface
//! never touches the navmesh or the filesystem.

use raf_core::i18n::t;
use raf_core::Language;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAlign, UiEventBinding, UiEventKind, UiFlow, UiLayout, UiNode, UiNodeKind,
    UiOverflow, UiScrollAxis, UiSizeMode, UiSpacing, UiSurface, UiTextInput, UiTextOverflow,
    UiTextStyle, UiToggle,
};

use crate::navigation_job::{NavigationJobPhase, NavigationJobStatus};
use crate::navigation_panel::{NavigationDebugLayer, NavigationRuntimeView};
use crate::panels::editor_bottom_dock_styles::bottom_style_sheet;

/// Rows rendered per authored group. The full graph remains available to the
/// JSON editor; this only bounds retained label nodes.
pub const NAVIGATION_PANEL_VISIBLE_ROWS: usize = 12;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NavigationPanelSection {
    #[default]
    Bake,
    Debug,
    Traffic,
}

impl NavigationPanelSection {
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Bake => "bake",
            Self::Debug => "debug",
            Self::Traffic => "traffic",
        }
    }

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Bake => "navigation.section.bake",
            Self::Debug => "navigation.section.debug",
            Self::Traffic => "navigation.section.traffic",
        }
    }

    pub const fn command(self) -> &'static str {
        match self {
            Self::Bake => "navigation.panel.section.bake",
            Self::Debug => "navigation.panel.section.debug",
            Self::Traffic => "navigation.panel.section.traffic",
        }
    }
}

/// Local panel drafts. Runtime facts always come from `runtime`.
#[derive(Clone, Debug)]
pub struct NavigationPanelHost {
    section: NavigationPanelSection,
    reference: String,
    reference_dirty: bool,
    reference_pending: bool,
    dry_run: bool,
    traffic_json: String,
    runtime: NavigationRuntimeView,
}

impl Default for NavigationPanelHost {
    fn default() -> Self {
        Self {
            section: NavigationPanelSection::Bake,
            reference: String::new(),
            reference_dirty: false,
            reference_pending: false,
            dry_run: false,
            traffic_json: String::new(),
            runtime: NavigationRuntimeView::default(),
        }
    }
}

impl NavigationPanelHost {
    pub fn section(&self) -> NavigationPanelSection {
        self.section
    }

    pub fn set_section(&mut self, section: NavigationPanelSection) -> bool {
        if self.section == section {
            return false;
        }
        self.section = section;
        true
    }

    pub fn reference(&self) -> &str {
        &self.reference
    }

    pub fn set_reference(&mut self, reference: impl Into<String>) {
        self.reference = reference.into();
        self.reference_dirty = true;
        self.reference_pending = false;
    }

    /// Adopts the path a job was started with and waits for the job result
    /// before replacing it with the canonical reference.
    pub fn begin_job_reference(&mut self, reference: impl Into<String>) {
        self.reference = reference.into();
        self.reference_dirty = false;
        self.reference_pending = true;
    }

    pub fn dry_run(&self) -> bool {
        self.dry_run
    }

    pub fn set_dry_run(&mut self, dry_run: bool) -> bool {
        if self.dry_run == dry_run {
            return false;
        }
        self.dry_run = dry_run;
        true
    }

    pub fn traffic_json(&self) -> &str {
        &self.traffic_json
    }

    pub fn set_traffic_json(&mut self, json: impl Into<String>) {
        self.traffic_json = json.into();
    }

    pub fn runtime(&self) -> &NavigationRuntimeView {
        &self.runtime
    }

    /// Merges a fresh runtime projection. Returns whether anything visible
    /// changed, so the workbench can request a retained-document rebuild.
    pub fn apply_runtime(&mut self, view: NavigationRuntimeView) -> bool {
        if !self.reference_dirty && !self.reference_pending {
            if let Some(reference) = view.reference.clone() {
                self.reference = reference;
            }
        }
        if self.reference_pending {
            match view.status {
                NavigationJobStatus::Success => {
                    if let Some(reference) = view.reference.clone() {
                        self.reference = reference;
                    }
                    self.reference_pending = false;
                }
                NavigationJobStatus::Running => {}
                _ => {
                    self.reference_pending = false;
                }
            }
        }
        // The dry-run toggle is a local draft. The runtime view only reports
        // what the last started job used, so it must not overwrite the control.
        let changed = self.runtime != view;
        if changed {
            self.runtime = view;
        }
        changed
    }

    pub fn traffic_visible_lanes(&self) -> usize {
        self.runtime
            .traffic
            .lanes
            .len()
            .min(NAVIGATION_PANEL_VISIBLE_ROWS)
    }
}

/// Every static label used by the panel. Tests assert both dictionaries contain
/// the key, which keeps a raw key from leaking into the UI.
pub const NAVIGATION_LOCALE_KEYS: &[&str] = &[
    "navigation.tab",
    "navigation.section.bake",
    "navigation.section.debug",
    "navigation.section.traffic",
    "navigation.bake.asset",
    "navigation.bake.path_hint",
    "navigation.bake.dry_run",
    "navigation.bake.dry_run_hint",
    "navigation.bake.run",
    "navigation.bake.load",
    "navigation.bake.rebuild",
    "navigation.bake.cancel",
    "navigation.bake.started",
    "navigation.bake.cancelled",
    "navigation.bake.no_asset",
    "navigation.load.started",
    "navigation.rebuild.started",
    "navigation.status.idle",
    "navigation.status.running",
    "navigation.status.success",
    "navigation.status.error",
    "navigation.status.cancelled",
    "navigation.phase.queued",
    "navigation.phase.baking",
    "navigation.phase.reading",
    "navigation.phase.finalizing",
    "navigation.stats.tiles",
    "navigation.stats.polygons",
    "navigation.stats.lanes",
    "navigation.stats.signals",
    "navigation.stats.crossings",
    "navigation.stats.hash",
    "navigation.stats.elapsed",
    "navigation.stats.warnings",
    "navigation.stats.progress",
    "navigation.error.label",
    "navigation.error.none",
    "navigation.error.path_required",
    "navigation.error.traffic_empty",
    "navigation.error.traffic_json",
    "navigation.error.operation",
    "navigation.unavailable",
    "navigation.asset.none",
    "navigation.play_required",
    "navigation.debug.budget",
    "navigation.debug.enabled",
    "navigation.debug.navmesh",
    "navigation.debug.paths",
    "navigation.debug.agents",
    "navigation.debug.traffic",
    "navigation.debug.signals",
    "navigation.debug.tiles",
    "navigation.traffic.title",
    "navigation.traffic.empty",
    "navigation.traffic.json",
    "navigation.traffic.json_hint",
    "navigation.traffic.apply",
    "navigation.traffic.save",
    "navigation.traffic.help",
    "navigation.traffic.requires_bake",
    "navigation.traffic.more",
    "navigation.units.points",
    "navigation.units.phases",
    "navigation.agents.title",
    "navigation.agents.empty",
    "navigation.agents.state.idle",
    "navigation.agents.state.walking",
    "navigation.agents.state.blocked",
    "navigation.agents.state.arrived",
    "navigation.agents.target_none",
    "navigation.agents.more",
];

pub fn build_navigation_surface(
    palette: StudioUiPalette,
    host: &NavigationPanelHost,
    width: f32,
    height: f32,
    language: Language,
) -> UiSurface {
    let mut root = UiNode::new("navigation.panel.root", UiNodeKind::Panel)
        .with_class("bottom-panel")
        .with_layout(UiLayout::fill(UiFlow::Column))
        .with_style(palette.panel_style());
    root = root.with_child(header(palette, host, width, language));
    root = root.with_child(
        UiNode::scroll_view("navigation.panel.body", UiScrollAxis::Vertical)
            .with_class("navigation-panel-scroll")
            .with_layout(UiLayout {
                flow: UiFlow::Column,
                align_items: UiAlign::Stretch,
                gap: 6.0,
                padding: UiSpacing::same(8.0),
                overflow: UiOverflow::ScrollY,
                grow: 1.0,
                ..UiLayout::default()
            })
            .with_child(match host.section {
                NavigationPanelSection::Bake => bake_section(palette, host, width, language),
                NavigationPanelSection::Debug => debug_section(palette, host, language),
                NavigationPanelSection::Traffic => {
                    traffic_section(palette, host, width, height, language)
                }
            })
            .with_child(error_line(palette, host, language)),
    );

    let mut surface = UiSurface::new("editor.bottom.navigation", palette, root);
    surface.style_sheet = bottom_style_sheet(palette);
    surface
}

fn header(
    palette: StudioUiPalette,
    host: &NavigationPanelHost,
    width: f32,
    language: Language,
) -> UiNode {
    let tokens = palette.tokens();
    let compact = width < 560.0;
    let mut header = UiNode::new("navigation.panel.header", UiNodeKind::Toolbar)
        .with_class("navigation-header")
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 2.0,
            padding: UiSpacing::xy(4.0, 2.0),
            overflow: UiOverflow::Clip,
            ..UiLayout::fixed(0.0, 30.0).with_width_mode(UiSizeMode::Fill)
        });
    for section in [
        NavigationPanelSection::Bake,
        NavigationPanelSection::Debug,
        NavigationPanelSection::Traffic,
    ] {
        let active = host.section == section;
        let mut tab = UiNode::new(
            format!("navigation.panel.section.{}", section.slug()),
            UiNodeKind::Button,
        )
        .with_class(if active {
            "bottom-tab bottom-tab-active"
        } else {
            "bottom-tab"
        })
        .with_layout(
            UiLayout::fixed(if compact { 62.0 } else { 86.0 }, 26.0).with_text_safe_area(true),
        )
        .with_text_key(section.label_key())
        .with_text_style(UiTextStyle::button(if active {
            tokens.text
        } else {
            tokens.text_muted
        }))
        .with_tooltip_key(section.label_key())
        .with_accessibility_label_key(section.label_key())
        .with_accessibility_selected(active)
        .focusable()
        .with_event(UiEventBinding::command(
            UiEventKind::Click,
            section.command(),
        ));
        if active {
            tab = tab.with_class("bottom-tab-active");
        }
        header = header.with_child(tab);
    }
    header = header.with_child(
        UiNode::new("navigation.panel.header.spacer", UiNodeKind::Panel)
            .with_layout(UiLayout::fixed(0.0, 20.0).fill_width().grow(1.0)),
    );
    header = header.with_child(
        UiNode::new("navigation.panel.status", UiNodeKind::Label)
            .with_class("navigation-status")
            .with_text_value(status_text(host, language))
            .with_text_style(UiTextStyle::body(status_color(host.runtime.status, tokens)))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fixed(if compact { 96.0 } else { 150.0 }, 22.0))
            .with_tooltip_value(status_text(host, language)),
    );
    header
}

fn bake_section(
    palette: StudioUiPalette,
    host: &NavigationPanelHost,
    width: f32,
    language: Language,
) -> UiNode {
    let tokens = palette.tokens();
    let runtime = &host.runtime;
    let running = runtime.status == NavigationJobStatus::Running;
    let mut section =
        UiNode::new("navigation.bake.section", UiNodeKind::Panel).with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Stretch,
            gap: 5.0,
            ..UiLayout::fit_content().fill_width()
        });

    let mut asset_row = UiNode::new("navigation.bake.asset-row", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 6.0,
            ..UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(
            UiNode::new("navigation.bake.asset", UiNodeKind::Label)
                .with_text_key("navigation.bake.asset")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(44.0, 22.0)),
        )
        .with_child(
            UiNode::text_input(
                "navigation.bake.path",
                UiTextInput {
                    value_key: "navigation.bake.path".to_string(),
                    placeholder_key: Some("navigation.bake.path_hint".to_string()),
                    max_length: 512,
                    multiline: false,
                    password: false,
                    submit_command: Some("navigation.panel.bake".to_string()),
                },
            )
            .with_text_value(host.reference.clone())
            .with_text_style(UiTextStyle::body(tokens.text))
            .with_layout(
                UiLayout::fixed(0.0, 26.0)
                    .fill_width()
                    .grow(1.0)
                    .with_text_safe_area(true),
            )
            .with_tooltip_key("navigation.bake.path_hint")
            .with_accessibility_label_key("navigation.bake.asset")
            .focusable(),
        );
    if width >= 470.0 {
        asset_row = asset_row.with_child(
            UiNode::toggle(
                "navigation.bake.dry-run",
                UiToggle::new("navigation.bake.dry-run", host.dry_run),
            )
            .with_class("navigation-toggle")
            .with_text_key("navigation.bake.dry_run")
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_layout(UiLayout::fixed(108.0, 24.0).with_text_safe_area(true))
            .with_tooltip_key("navigation.bake.dry_run_hint")
            .with_accessibility_label_key("navigation.bake.dry_run"),
        );
    }
    section = section.with_child(asset_row);
    if width < 470.0 {
        section = section.with_child(
            UiNode::toggle(
                "navigation.bake.dry-run",
                UiToggle::new("navigation.bake.dry-run", host.dry_run),
            )
            .with_class("navigation-toggle")
            .with_text_key("navigation.bake.dry_run")
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_layout(UiLayout::fixed(0.0, 24.0).fill_width())
            .with_tooltip_key("navigation.bake.dry_run_hint")
            .with_accessibility_label_key("navigation.bake.dry_run"),
        );
    }

    let actions = UiNode::new("navigation.bake.actions", UiNodeKind::Toolbar)
        .with_layout(UiLayout {
            flow: UiFlow::RowWrap,
            align_items: UiAlign::Center,
            gap: 4.0,
            ..UiLayout::fit_content().fill_width()
        })
        .with_child(action_button(
            "navigation.bake.run",
            "navigation.bake.run",
            "navigation.panel.bake",
            palette,
            running,
            72.0,
        ))
        .with_child(action_button(
            "navigation.bake.load",
            "navigation.bake.load",
            "navigation.panel.load",
            palette,
            !runtime.project_open || running,
            72.0,
        ))
        .with_child(action_button(
            "navigation.bake.rebuild",
            "navigation.bake.rebuild",
            "navigation.panel.rebuild",
            palette,
            running,
            84.0,
        ))
        .with_child(action_button(
            "navigation.bake.cancel",
            "navigation.bake.cancel",
            "navigation.panel.cancel",
            palette,
            !running,
            72.0,
        ));
    section = section.with_child(actions);

    let mut status_row = UiNode::new("navigation.bake.status-row", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 10.0,
            ..UiLayout::fixed(0.0, 22.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(
            UiNode::new("navigation.bake.status", UiNodeKind::Label)
                .with_text_value(t(status_key(runtime.status), language))
                .with_text_style(UiTextStyle::button(status_color(runtime.status, tokens)))
                .with_layout(UiLayout::fixed(84.0, 20.0).with_text_safe_area(true)),
        );
    if running {
        status_row = status_row.with_child(
            UiNode::new("navigation.bake.phase", UiNodeKind::Label)
                .with_text_value(t(phase_key(runtime.phase), language))
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(84.0, 20.0)),
        );
        if runtime.tile_count > 0 {
            status_row = status_row.with_child(
                UiNode::new("navigation.bake.progress", UiNodeKind::Label)
                    .with_text_value(format!(
                        "{} {}/{}",
                        t("navigation.stats.progress", language),
                        runtime.tiles_done.min(runtime.tile_count),
                        runtime.tile_count
                    ))
                    .with_text_style(UiTextStyle::body(tokens.text_muted))
                    .with_layout(UiLayout::fixed(0.0, 20.0).fill_width().grow(1.0)),
            );
        }
    } else if runtime.elapsed_ms > 0 {
        status_row = status_row.with_child(
            UiNode::new("navigation.bake.elapsed", UiNodeKind::Label)
                .with_text_value(format!(
                    "{} {}",
                    t("navigation.stats.elapsed", language),
                    format_elapsed(runtime.elapsed_ms)
                ))
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 20.0).fill_width().grow(1.0)),
        );
    }
    section = section.with_child(status_row);

    section = section.with_child(
        UiNode::new("navigation.bake.stats", UiNodeKind::Label)
            .with_text_value(format!(
                "{}: {}   {}: {}   {}: {}   {}: {}   {}: {}",
                t("navigation.stats.tiles", language),
                runtime.tiles,
                t("navigation.stats.polygons", language),
                runtime.polygons,
                t("navigation.stats.lanes", language),
                runtime.lanes,
                t("navigation.stats.signals", language),
                runtime.signals,
                t("navigation.stats.crossings", language),
                runtime.crossings
            ))
            .with_text_style(UiTextStyle::body(tokens.text))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fixed(0.0, 20.0).fill_width())
            .with_tooltip_value(format!(
                "{} {} / {} {} / {} {}",
                runtime.tiles,
                t("navigation.stats.tiles", language),
                runtime.polygons,
                t("navigation.stats.polygons", language),
                runtime.lanes,
                t("navigation.stats.lanes", language)
            )),
    );
    section = section.with_child(
        UiNode::new("navigation.bake.hash", UiNodeKind::Label)
            .with_text_value(format!(
                "{}: {}",
                t("navigation.stats.hash", language),
                if runtime.hash.is_empty() {
                    "-"
                } else {
                    runtime.hash.as_str()
                }
            ))
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fixed(0.0, 18.0).fill_width())
            .with_tooltip_value(runtime.hash.clone()),
    );
    if !runtime.warnings.is_empty() {
        section = section.with_child(
            UiNode::new("navigation.bake.warnings", UiNodeKind::Label)
                .with_text_value(format!(
                    "{}: {}",
                    t("navigation.stats.warnings", language),
                    runtime.warnings.len()
                ))
                .with_text_style(UiTextStyle::body(tokens.warning))
                .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
        );
    }
    if !runtime.project_open {
        section = section.with_child(
            UiNode::new("navigation.bake.unavailable", UiNodeKind::Label)
                .with_text_key("navigation.unavailable")
                .with_text_style(UiTextStyle::body(tokens.warning))
                .with_layout(UiLayout::fit_content().fill_width()),
        );
    } else if !runtime.baked && runtime.status == NavigationJobStatus::Idle {
        section = section.with_child(
            UiNode::new("navigation.bake.no-asset", UiNodeKind::Label)
                .with_text_key("navigation.bake.no_asset")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fit_content().fill_width()),
        );
    }
    section
}

fn debug_section(
    palette: StudioUiPalette,
    host: &NavigationPanelHost,
    language: Language,
) -> UiNode {
    let tokens = palette.tokens();
    let mut section =
        UiNode::new("navigation.debug.section", UiNodeKind::Panel).with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Stretch,
            gap: 3.0,
            ..UiLayout::fit_content().fill_width()
        });
    for layer in NavigationDebugLayer::ALL {
        let value = match layer {
            NavigationDebugLayer::Overlay => host.runtime.debug.enabled,
            NavigationDebugLayer::Navmesh => host.runtime.debug.navmesh,
            NavigationDebugLayer::Paths => host.runtime.debug.paths,
            NavigationDebugLayer::Agents => host.runtime.debug.agents,
            NavigationDebugLayer::Traffic => host.runtime.debug.traffic,
            NavigationDebugLayer::Signals => host.runtime.debug.signals,
            NavigationDebugLayer::Tiles => host.runtime.debug.tiles,
        };
        let id = format!("navigation.debug.{}", layer.slug());
        section = section.with_child(
            UiNode::toggle(id.clone(), UiToggle::new(id, value))
                .with_class("navigation-toggle")
                .with_text_key(layer.label_key())
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 25.0).fill_width())
                .with_tooltip_key(layer.label_key())
                .with_accessibility_label_key(layer.label_key())
                .with_accessibility_checked(value),
        );
    }
    section = section.with_child(
        UiNode::new("navigation.debug.budget", UiNodeKind::Label)
            .with_text_key("navigation.debug.budget")
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
    );
    section = section.with_child(
        UiNode::new("navigation.debug.play-note", UiNodeKind::Label)
            .with_text_key("navigation.play_required")
            .with_text_style(UiTextStyle::body(tokens.warning))
            .with_layout(UiLayout::fit_content().fill_width()),
    );
    section = section.with_child(bound_agents(palette, host, language));
    section
}

fn bound_agents(
    palette: StudioUiPalette,
    host: &NavigationPanelHost,
    language: Language,
) -> UiNode {
    let tokens = palette.tokens();
    let runtime = &host.runtime;
    let mut section =
        UiNode::new("navigation.agents.section", UiNodeKind::Panel).with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Stretch,
            gap: 3.0,
            ..UiLayout::fit_content().fill_width()
        });
    section = section.with_child(
        UiNode::new("navigation.agents.title", UiNodeKind::Label)
            .with_text_key("navigation.agents.title")
            .with_text_style(UiTextStyle::button(tokens.text))
            .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
    );
    if runtime.bound_agent_total == 0 {
        section = section.with_child(
            UiNode::new("navigation.agents.empty", UiNodeKind::Label)
                .with_text_key("navigation.agents.empty")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
        );
        return section;
    }
    for (index, row) in runtime.bound_agents.iter().enumerate() {
        let state = match row.state.as_str() {
            "walking" => t("navigation.agents.state.walking", language),
            "blocked" => t("navigation.agents.state.blocked", language),
            "arrived" => t("navigation.agents.state.arrived", language),
            _ => t("navigation.agents.state.idle", language),
        };
        let target = row.target.map_or_else(
            || t("navigation.agents.target_none", language),
            |[x, z]| format!("({x:.1}, {z:.1})"),
        );
        section = section.with_child(
            UiNode::new(format!("navigation.agents.row.{index}"), UiNodeKind::Label)
                .with_text_value(format!(
                    "{} · #{} · {} · {} · {:.1} m/s",
                    row.entity, row.agent, state, target, row.speed
                ))
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
        );
    }
    if runtime.bound_agent_total > runtime.bound_agents.len() {
        section = section.with_child(
            UiNode::new("navigation.agents.more", UiNodeKind::Label)
                .with_text_value(format!(
                    "+{} {}",
                    runtime.bound_agent_total - runtime.bound_agents.len(),
                    t("navigation.agents.more", language)
                ))
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
        );
    }
    section
}

fn traffic_section(
    palette: StudioUiPalette,
    host: &NavigationPanelHost,
    width: f32,
    height: f32,
    language: Language,
) -> UiNode {
    let tokens = palette.tokens();
    let runtime = &host.runtime;
    let mut section =
        UiNode::new("navigation.traffic.section", UiNodeKind::Panel).with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Stretch,
            gap: 5.0,
            ..UiLayout::fit_content().fill_width()
        });
    section = section.with_child(
        UiNode::new("navigation.traffic.counts", UiNodeKind::Label)
            .with_text_value(format!(
                "{}: {}   {}: {}   {}: {}",
                t("navigation.stats.lanes", language),
                runtime.traffic.lane_total,
                t("navigation.stats.signals", language),
                runtime.traffic.signal_total,
                t("navigation.stats.crossings", language),
                runtime.traffic.crossing_total
            ))
            .with_text_style(UiTextStyle::button(tokens.text))
            .with_layout(UiLayout::fixed(0.0, 20.0).fill_width()),
    );
    if !runtime.baked {
        section = section.with_child(
            UiNode::new("navigation.traffic.requires-bake", UiNodeKind::Label)
                .with_text_key("navigation.traffic.requires_bake")
                .with_text_style(UiTextStyle::body(tokens.warning))
                .with_layout(UiLayout::fit_content().fill_width()),
        );
    }

    let wide = width >= 720.0;
    let mut columns =
        UiNode::new("navigation.traffic.columns", UiNodeKind::Panel).with_layout(UiLayout {
            flow: if wide { UiFlow::Row } else { UiFlow::Column },
            align_items: UiAlign::Start,
            gap: 10.0,
            ..UiLayout::fit_content().fill_width()
        });
    let list_width = if wide { (width * 0.42).max(240.0) } else { 0.0 };
    columns = columns.with_child(traffic_list(palette, host, list_width, height, language));
    let mut editor =
        UiNode::new("navigation.traffic.editor", UiNodeKind::Panel).with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Stretch,
            gap: 4.0,
            grow: 1.0,
            min_size: [240.0, 0.0],
            ..UiLayout::fit_content().fill_width()
        });
    editor = editor.with_child(
        UiNode::new("navigation.traffic.json-label", UiNodeKind::Label)
            .with_text_key("navigation.traffic.json")
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
    );
    editor = editor.with_child(
        UiNode::text_input(
            "navigation.traffic.json",
            UiTextInput {
                value_key: "navigation.traffic.json".to_string(),
                placeholder_key: Some("navigation.traffic.json_hint".to_string()),
                max_length: 16_384,
                multiline: true,
                password: false,
                submit_command: None,
            },
        )
        .with_text_value(host.traffic_json.clone())
        .with_text_style(UiTextStyle::body(tokens.text))
        .with_layout(
            UiLayout::fixed(0.0, if wide { 116.0 } else { 92.0 })
                .fill_width()
                .with_text_safe_area(true),
        )
        .with_tooltip_key("navigation.traffic.help")
        .with_accessibility_label_key("navigation.traffic.json")
        .focusable(),
    );
    editor = editor.with_child(
        UiNode::new("navigation.traffic.actions", UiNodeKind::Toolbar)
            .with_layout(UiLayout {
                flow: UiFlow::RowWrap,
                align_items: UiAlign::Center,
                gap: 4.0,
                ..UiLayout::fit_content().fill_width()
            })
            .with_child(action_button(
                "navigation.traffic.apply",
                "navigation.traffic.apply",
                "navigation.panel.traffic.apply",
                palette,
                false,
                78.0,
            ))
            .with_child(action_button(
                "navigation.traffic.save",
                "navigation.traffic.save",
                "navigation.panel.traffic.save",
                palette,
                !runtime.baked,
                92.0,
            )),
    );
    editor = editor.with_child(
        UiNode::new("navigation.traffic.help", UiNodeKind::Label)
            .with_text_key("navigation.traffic.help")
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fixed(0.0, 34.0).fill_width()),
    );
    editor = editor.with_child(
        UiNode::new("navigation.traffic.play-note", UiNodeKind::Label)
            .with_text_key("navigation.play_required")
            .with_text_style(UiTextStyle::body(tokens.warning))
            .with_layout(UiLayout::fit_content().fill_width()),
    );
    columns = columns.with_child(editor);
    section = section.with_child(columns);
    section
}

fn traffic_list(
    palette: StudioUiPalette,
    host: &NavigationPanelHost,
    width: f32,
    height: f32,
    language: Language,
) -> UiNode {
    let tokens = palette.tokens();
    let list_height = if width > 0.0 {
        (height - 64.0).clamp(96.0, 260.0)
    } else {
        140.0
    };
    let mut list =
        UiNode::new("navigation.traffic.list", UiNodeKind::Panel).with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Stretch,
            gap: 4.0,
            grow: if width > 0.0 { 0.0 } else { 1.0 },
            min_size: [if width > 0.0 { width } else { 220.0 }, 0.0],
            overflow: UiOverflow::Clip,
            ..UiLayout::fixed(if width > 0.0 { width } else { 0.0 }, list_height).with_width_mode(
                if width > 0.0 {
                    UiSizeMode::Fixed
                } else {
                    UiSizeMode::Fill
                },
            )
        });
    let groups = [
        (
            "lanes",
            "navigation.stats.lanes",
            host.runtime.traffic.lane_total,
            host.runtime
                .traffic
                .lanes
                .iter()
                .take(NAVIGATION_PANEL_VISIBLE_ROWS)
                .map(|lane| {
                    format!(
                        "#{}  {:.1} m  {:.1} m/s  {} {}",
                        lane.id,
                        lane.width,
                        lane.speed_limit,
                        lane.points,
                        t("navigation.units.points", language)
                    )
                })
                .collect::<Vec<_>>(),
        ),
        (
            "signals",
            "navigation.stats.signals",
            host.runtime.traffic.signal_total,
            host.runtime
                .traffic
                .signals
                .iter()
                .take(NAVIGATION_PANEL_VISIBLE_ROWS)
                .map(|signal| {
                    format!(
                        "#{}  {}  {:.1}s  {} {}",
                        signal.id,
                        signal.phase_name,
                        signal.phase_remaining,
                        signal.phases,
                        t("navigation.units.phases", language)
                    )
                })
                .collect::<Vec<_>>(),
        ),
        (
            "crossings",
            "navigation.stats.crossings",
            host.runtime.traffic.crossing_total,
            host.runtime
                .traffic
                .crossings
                .iter()
                .take(NAVIGATION_PANEL_VISIBLE_ROWS)
                .map(|crossing| {
                    format!(
                        "#{}  ({:.1}, {:.1})  {:.1}x{:.1}  {} {}",
                        crossing.id,
                        crossing.position[0],
                        crossing.position[1],
                        crossing.width,
                        crossing.length,
                        t("navigation.stats.signals", language),
                        crossing
                            .signal
                            .map_or_else(|| "-".to_string(), |signal| format!("#{signal}"))
                    )
                })
                .collect::<Vec<_>>(),
        ),
    ];
    let total_rows = groups
        .iter()
        .map(|(_, _, _, rows)| rows.len())
        .sum::<usize>();
    let mut scroll = UiNode::scroll_view("navigation.traffic.list-scroll", UiScrollAxis::Vertical)
        .with_class("navigation-traffic-scroll")
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            align_items: UiAlign::Stretch,
            gap: 2.0,
            overflow: UiOverflow::ScrollY,
            grow: 1.0,
            ..UiLayout::default()
        });
    if total_rows == 0 {
        scroll = scroll.with_child(
            UiNode::new("navigation.traffic.empty", UiNodeKind::Label)
                .with_text_key("navigation.traffic.empty")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 20.0).fill_width()),
        );
    } else {
        for (group, heading, total, rows) in groups {
            scroll = scroll.with_child(
                UiNode::new(
                    format!("navigation.traffic.{group}.heading"),
                    UiNodeKind::Label,
                )
                .with_text_value(format!("{}  ({total})", t(heading, language)))
                .with_text_style(UiTextStyle::button(tokens.text))
                .with_layout(UiLayout::fixed(0.0, 20.0).fill_width()),
            );
            for (index, row) in rows.iter().enumerate() {
                scroll = scroll.with_child(
                    UiNode::new(
                        format!("navigation.traffic.{group}.row.{index}"),
                        UiNodeKind::Label,
                    )
                    .with_text_value(row.clone())
                    .with_text_style(UiTextStyle::body(tokens.text_muted))
                    .with_text_overflow(UiTextOverflow::Ellipsis)
                    .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
                );
            }
            if total > rows.len() {
                scroll = scroll.with_child(
                    UiNode::new(
                        format!("navigation.traffic.{group}.more"),
                        UiNodeKind::Label,
                    )
                    .with_text_value(format!(
                        "+{} {}",
                        total - rows.len(),
                        t("navigation.traffic.more", language)
                    ))
                    .with_text_style(UiTextStyle::body(tokens.text_muted))
                    .with_layout(UiLayout::fixed(0.0, 16.0).fill_width()),
                );
            }
        }
    }
    list = list.with_child(scroll);
    list
}

fn error_line(palette: StudioUiPalette, host: &NavigationPanelHost, language: Language) -> UiNode {
    let tokens = palette.tokens();
    UiNode::new("navigation.error", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 6.0,
            ..UiLayout::fixed(0.0, 20.0).with_width_mode(UiSizeMode::Fill)
        })
        .with_child(
            UiNode::new("navigation.error.label", UiNodeKind::Label)
                .with_text_key("navigation.error.label")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(72.0, 18.0)),
        )
        .with_child(
            UiNode::new("navigation.error.value", UiNodeKind::Label)
                .with_text_value(
                    host.runtime
                        .error
                        .clone()
                        .unwrap_or_else(|| t("navigation.error.none", language)),
                )
                .with_text_style(UiTextStyle::body(if host.runtime.error.is_some() {
                    tokens.danger
                } else {
                    tokens.text_muted
                }))
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_layout(UiLayout::fixed(0.0, 18.0).fill_width().grow(1.0))
                .with_tooltip_value(host.runtime.error.clone().unwrap_or_default()),
        )
}

fn action_button(
    id: &str,
    label_key: &str,
    command: &str,
    palette: StudioUiPalette,
    disabled: bool,
    width: f32,
) -> UiNode {
    let tokens = palette.tokens();
    UiNode::new(id, UiNodeKind::Button)
        .with_class("navigation-action-button")
        .with_layout(UiLayout::fixed(width, 26.0).with_text_safe_area(true))
        .with_text_key(label_key)
        .with_text_style(UiTextStyle::button(if disabled {
            tokens.text_muted
        } else {
            tokens.text
        }))
        .with_tooltip_key(label_key)
        .with_accessibility_label_key(label_key)
        .focusable()
        .disabled(disabled)
        .with_event(UiEventBinding::command(UiEventKind::Click, command))
}

fn status_key(status: NavigationJobStatus) -> &'static str {
    match status {
        NavigationJobStatus::Idle => "navigation.status.idle",
        NavigationJobStatus::Running => "navigation.status.running",
        NavigationJobStatus::Success => "navigation.status.success",
        NavigationJobStatus::Error => "navigation.status.error",
        NavigationJobStatus::Cancelled => "navigation.status.cancelled",
    }
}

fn phase_key(phase: NavigationJobPhase) -> &'static str {
    match phase {
        NavigationJobPhase::Idle => "navigation.status.idle",
        NavigationJobPhase::Queued => "navigation.phase.queued",
        NavigationJobPhase::Baking => "navigation.phase.baking",
        NavigationJobPhase::Reading => "navigation.phase.reading",
        NavigationJobPhase::Finalizing => "navigation.phase.finalizing",
    }
}

fn status_text(host: &NavigationPanelHost, language: Language) -> String {
    let runtime = &host.runtime;
    if runtime.status == NavigationJobStatus::Running {
        return format!(
            "{} · {}",
            t(status_key(runtime.status), language),
            t(phase_key(runtime.phase), language)
        );
    }
    t(status_key(runtime.status), language)
}

fn status_color(status: NavigationJobStatus, tokens: raf_ui::UiTokens) -> [u8; 4] {
    match status {
        NavigationJobStatus::Idle => tokens.text_muted,
        NavigationJobStatus::Running => tokens.warning,
        NavigationJobStatus::Success => tokens.positive,
        NavigationJobStatus::Error => tokens.danger,
        NavigationJobStatus::Cancelled => tokens.text_muted,
    }
}

fn format_elapsed(elapsed_ms: u64) -> String {
    if elapsed_ms < 1000 {
        format!("{elapsed_ms} ms")
    } else {
        format!("{:.2} s", elapsed_ms as f32 / 1000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raf_render::api_graphic_basic::ui_surface::StudioUiPalette;

    fn child<'a>(node: &'a UiNode, id: &str) -> &'a UiNode {
        find_node(node, id).unwrap_or_else(|| panic!("missing node {id}"))
    }

    fn find_node<'a>(node: &'a UiNode, id: &str) -> Option<&'a UiNode> {
        if node.id == id {
            return Some(node);
        }
        node.children
            .iter()
            .find_map(|candidate| find_node(candidate, id))
    }

    #[test]
    fn navigation_panel_builds_with_no_project_or_nav_asset() {
        let host = NavigationPanelHost::default();
        let surface = build_navigation_surface(
            StudioUiPalette::IndustrialDark,
            &host,
            720.0,
            220.0,
            Language::English,
        );
        assert!(find_node(&surface.root, "navigation.panel.root").is_some());
        assert!(find_node(&surface.root, "navigation.bake.path").is_some());
        let load = child(&surface.root, "navigation.bake.load");
        assert!(load.disabled);
        let status = child(&surface.root, "navigation.bake.status");
        let idle = t("navigation.status.idle", Language::English);
        assert_eq!(status.text_value.as_deref(), Some(idle.as_str()));
        let error = child(&surface.root, "navigation.error.value");
        let no_errors = t("navigation.error.none", Language::English);
        assert_eq!(error.text_value.as_deref(), Some(no_errors.as_str()));
    }

    #[test]
    fn navigation_panel_renders_a_command_error_in_its_own_row() {
        let mut host = NavigationPanelHost::default();
        let mut view = NavigationRuntimeView::default();
        view.status = NavigationJobStatus::Error;
        view.error = Some("lane width must be in [0.5, 20]".into());
        host.apply_runtime(view);
        let surface = build_navigation_surface(
            StudioUiPalette::IndustrialDark,
            &host,
            720.0,
            220.0,
            Language::English,
        );
        let error = child(&surface.root, "navigation.error.value");
        assert_eq!(
            error.text_value.as_deref(),
            Some("lane width must be in [0.5, 20]")
        );
    }

    #[test]
    fn navigation_debug_toggle_state_is_reflected_by_the_surface() {
        let mut host = NavigationPanelHost::default();
        host.set_section(NavigationPanelSection::Debug);
        let mut view = NavigationRuntimeView::default();
        view.debug.enabled = true;
        view.debug.paths = false;
        host.apply_runtime(view);
        let surface = build_navigation_surface(
            StudioUiPalette::IndustrialDark,
            &host,
            720.0,
            320.0,
            Language::English,
        );
        let paths = child(&surface.root, "navigation.debug.paths");
        let toggle = paths.control.toggle().expect("paths toggle");
        assert!(!toggle.value);
        let overlay = child(&surface.root, "navigation.debug.enabled");
        assert!(overlay.control.toggle().expect("overlay toggle").value);
    }

    #[test]
    fn navigation_traffic_rows_are_rendered_and_capped() {
        let mut host = NavigationPanelHost::default();
        host.set_section(NavigationPanelSection::Traffic);
        let mut view = NavigationRuntimeView::default();
        view.baked = true;
        view.project_open = true;
        view.traffic.lane_total = 1;
        view.traffic
            .lanes
            .push(crate::navigation_panel::NavigationLaneRow {
                id: 7,
                width: 3.5,
                speed_limit: 12.0,
                points: 2,
                length: 10.0,
            });
        host.apply_runtime(view);
        let surface = build_navigation_surface(
            StudioUiPalette::IndustrialDark,
            &host,
            900.0,
            320.0,
            Language::English,
        );
        let row = child(&surface.root, "navigation.traffic.lanes.row.0");
        assert!(row.text_value.as_deref().unwrap_or_default().contains("#7"));
        assert_eq!(host.traffic_visible_lanes(), 1);
    }

    #[test]
    fn navigation_locale_keys_exist_in_english_and_spanish() {
        for key in NAVIGATION_LOCALE_KEYS {
            let english = t(key, Language::English);
            let spanish = t(key, Language::Spanish);
            assert_ne!(&english, key, "missing English locale key {key}");
            assert_ne!(&spanish, key, "missing Spanish locale key {key}");
        }
    }
}
