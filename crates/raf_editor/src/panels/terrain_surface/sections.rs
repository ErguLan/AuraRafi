//! Section bodies of the Terrain panel.
//!
//! Every section owns one authoring concern. The panel never shows a single
//! flat form: the author always sees the group that matches the task.

use raf_core::config::Language;
use raf_core::i18n::t;
use raf_render::api_graphic_basic::ui_surface::{
    StudioUiPalette, UiAlign, UiFlow, UiLayout, UiNode, UiNodeKind, UiSizeMode, UiTextInput,
    UiTextOverflow, UiTextStyle, UiToggle,
};

use crate::commands::terrain::TERRAIN_COMMAND_DEFAULT_MAX_CHUNKS;
use crate::terrain_job::TerrainJobStatus;
use crate::terrain_workspace::{TerrainMeasureState, TerrainPanelSection, TerrainTool};

use super::hierarchy::build_terrain_hierarchy;
use super::layers::{build_auto_rules, build_layer_stack, build_paint_modes};
use super::presets::build_preset_grid;
use super::region::build_region_body;
use super::widgets::{
    action_button, column, note_line, number_field, row, section_title, separator, stat_line,
};
use super::{status_color, status_key, TerrainPanelHost, TerrainPanelView};

/// Builds the body of the active section.
pub fn build_section(
    palette: StudioUiPalette,
    view: &TerrainPanelView<'_>,
    width: f32,
    height: f32,
) -> UiNode {
    let host = view.host;
    let tool = view.tool;
    let language = view.language;
    match host.section() {
        TerrainPanelSection::Asset => asset_section(palette, view, width, language),
        TerrainPanelSection::Sculpt => sculpt_section(palette, view, tool, language),
        TerrainPanelSection::Paint => paint_section(palette, view, tool, width, language),
        TerrainPanelSection::Region => region_section(palette, view, width, language),
        TerrainPanelSection::Debug => debug_section(palette, host, language),
    }
}

fn asset_section(
    palette: StudioUiPalette,
    view: &TerrainPanelView<'_>,
    width: f32,
    language: Language,
) -> UiNode {
    let host = view.host;
    let tokens = palette.tokens();
    let runtime = host.runtime();
    let mut section = column("terrain.asset.section");

    let mut path_row = row("terrain.asset.path-row", 28.0);
    path_row = path_row.with_child(super::widgets::field_label(
        palette,
        "terrain.asset.path.label",
        "terrain.asset.path",
        44.0,
    ));
    path_row = path_row.with_child(
        UiNode::text_input(
            "terrain.asset.path",
            UiTextInput {
                value_key: "terrain.asset.path".to_string(),
                placeholder_key: Some("terrain.asset.path_hint".to_string()),
                max_length: 512,
                multiline: false,
                password: false,
                submit_command: Some("terrain.panel.refresh".to_string()),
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
        .with_tooltip_key("terrain.asset.path_hint")
        .with_accessibility_label_key("terrain.asset.path")
        .focusable(),
    );
    path_row = path_row.with_child(action_button(
        "terrain.asset.refresh",
        "terrain.asset.refresh",
        "terrain.panel.refresh",
        palette,
        false,
        68.0,
    ));
    section = section.with_child(path_row);

    section = section.with_child(section_title(
        palette,
        "terrain.presets.title",
        "terrain.presets",
    ));
    section = section.with_child(build_preset_grid(
        palette,
        view.thumbnails,
        width,
        host.selected_preset(),
    ));

    section = section.with_child(separator(palette, "terrain.asset.separator"));
    section = section.with_child(section_title(
        palette,
        "terrain.asset.generator.title",
        "terrain.asset.generator",
    ));
    let mut numbers = row("terrain.asset.numbers", 44.0);
    numbers = numbers
        .with_child(number_field(
            palette,
            "terrain.asset.seed",
            "terrain.asset.seed",
            &host.seed().to_string(),
            70.0,
        ))
        .with_child(number_field(
            palette,
            "terrain.asset.lod",
            "terrain.asset.lod",
            &host.lod_bias().to_string(),
            70.0,
        ))
        .with_child(number_field(
            palette,
            "terrain.asset.view_distance",
            "terrain.asset.view_distance",
            &host.view_distance_m().to_string(),
            92.0,
        ));
    section = section.with_child(numbers);

    let mut create_row = row("terrain.asset.create-row", 44.0);
    for (key, value, width_px) in [
        ("terrain.asset.size", host.size_m().to_string(), 74.0),
        (
            "terrain.asset.chunk_size",
            host.chunk_size_m().to_string(),
            74.0,
        ),
        (
            "terrain.asset.resolution",
            host.resolution_m().to_string(),
            74.0,
        ),
        (
            "terrain.asset.height_scale",
            host.height_scale_m().to_string(),
            74.0,
        ),
        (
            "terrain.asset.base_height",
            host.base_height_m().to_string(),
            74.0,
        ),
    ] {
        create_row = create_row.with_child(number_field(palette, key, key, &value, width_px));
    }
    section = section.with_child(create_row);

    let mut actions = row("terrain.asset.actions", 28.0);
    actions = actions
        .with_child(action_button(
            "terrain.asset.create",
            "terrain.asset.create",
            "terrain.panel.create",
            palette,
            !runtime.project_open,
            74.0,
        ))
        .with_child(action_button(
            "terrain.asset.apply-node",
            "terrain.asset.apply_node",
            "terrain.panel.apply-node",
            palette,
            !runtime.project_open,
            92.0,
        ))
        .with_child(action_button(
            "terrain.bake.run",
            "terrain.bake.run",
            "terrain.panel.bake",
            palette,
            !runtime.project_open || runtime.status == TerrainJobStatus::Running,
            74.0,
        ))
        .with_child(action_button(
            "terrain.bake.radius",
            "terrain.bake.radius",
            "terrain.panel.bake-radius",
            palette,
            !runtime.project_open || runtime.status == TerrainJobStatus::Running,
            84.0,
        ))
        .with_child(action_button(
            "terrain.bake.cancel",
            "terrain.bake.cancel",
            "terrain.panel.cancel",
            palette,
            runtime.status != TerrainJobStatus::Running,
            74.0,
        ));
    section = section.with_child(actions);

    let mut remove = row("terrain.asset.remove.row", 30.0);
    remove = remove.with_child(action_button(
        "terrain.asset.remove",
        "terrain.asset.remove",
        "terrain.panel.remove-root",
        palette,
        !runtime.project_open,
        120.0,
    ));
    section = section.with_child(remove);
    section = section.with_child(note_line(
        palette,
        "terrain.asset.remove_hint",
        "terrain.asset.remove_hint",
    ));

    section = section.with_child(
        UiNode::toggle(
            "terrain.asset.overwrite",
            UiToggle::new("terrain.asset.overwrite", host.overwrite()),
        )
        .with_class("terrain-toggle")
        .with_text_key("terrain.asset.overwrite")
        .with_text_style(UiTextStyle::body(tokens.text_muted))
        .with_layout(UiLayout::fixed(0.0, 24.0).fill_width())
        .with_accessibility_label_key("terrain.asset.overwrite"),
    );

    section = section.with_child(separator(palette, "terrain.hierarchy.separator"));
    section = section.with_child(section_title(
        palette,
        "terrain.hierarchy.title",
        "terrain.hierarchy",
    ));
    section = section.with_child(build_terrain_hierarchy(palette, &[], None));

    section = section.with_child(summary_block(palette, host, language));
    section = section.with_child(bake_status(palette, host, language));
    if runtime.status == TerrainJobStatus::Idle {
        let hint = if runtime.project_open {
            "terrain.asset.path_hint"
        } else {
            "terrain.asset.unavailable"
        };
        section = section.with_child(note_line(palette, "terrain.asset.hint", hint));
    }
    section
}

fn sculpt_section(
    palette: StudioUiPalette,
    view: &TerrainPanelView<'_>,
    tool: TerrainTool,
    language: Language,
) -> UiNode {
    let host = view.host;
    let tokens = palette.tokens();
    let runtime = host.runtime();
    let mut section = column("terrain.sculpt.section");
    section = section.with_child(section_title(
        palette,
        "terrain.sculpt.tool.title",
        "terrain.sculpt.tool",
    ));
    let mut tool_row = row("terrain.sculpt.tool.row", 40.0);
    tool_row = tool_row.with_child(
        UiNode::new("terrain.sculpt.tool.name", UiNodeKind::Label)
            .with_text_key(tool.label_key())
            .with_text_style(UiTextStyle::panel_title(tokens.text))
            .with_layout(UiLayout::fit_content()),
    );
    tool_row = tool_row.with_child(
        UiNode::new("terrain.sculpt.tool.description", UiNodeKind::Label)
            .with_text_key(tool.description_key())
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fixed(0.0, 18.0).fill_width().grow(1.0)),
    );
    section = section.with_child(tool_row);
    if tool == TerrainTool::Delete {
        section = section.with_child(note_line(
            palette,
            "terrain.asset.remove_hint",
            "terrain.asset.remove_hint",
        ));
        section = section.with_child(action_button(
            "terrain.sculpt.delete",
            "terrain.asset.remove",
            "terrain.panel.remove-root",
            palette,
            !runtime.project_open,
            132.0,
        ));
        return section;
    }
    if tool == TerrainTool::Measure {
        return section.with_child(measure_block(palette, view.measure, language));
    }
    section = section.with_child(note_line(
        palette,
        "terrain.sculpt.brush.hint",
        "terrain.sculpt.brush_hint",
    ));
    if let Some(preset) = host.selected_preset() {
        let mut stamp = row("terrain.sculpt.stamp", 30.0);
        stamp = stamp.with_child(
            UiNode::new("terrain.sculpt.stamp.name", UiNodeKind::Label)
                .with_text_value(format!(
                    "{}: {}",
                    t("terrain.sculpt.stamp.title", language),
                    t(&format!("terrain.preset.{preset}"), language)
                ))
                .with_text_style(UiTextStyle::body(tokens.accent))
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_layout(UiLayout::fixed(0.0, 18.0).fill_width().grow(1.0)),
        );
        stamp = stamp.with_child(action_button(
            "terrain.stamp.cancel",
            "terrain.stamp.cancel",
            "terrain.stamp.cancel",
            palette,
            false,
            92.0,
        ));
        section = section.with_child(stamp);
        section = section.with_child(note_line(
            palette,
            "terrain.sculpt.stamp.hint",
            "terrain.sculpt.stamp_hint",
        ));
    }

    let mut position = row("terrain.sculpt.position", 44.0);
    position = position
        .with_child(number_field(
            palette,
            "terrain.brush.x",
            "terrain.brush.x",
            &host
                .brush_x()
                .map(|value| format!("{value:.2}"))
                .unwrap_or_default(),
            84.0,
        ))
        .with_child(number_field(
            palette,
            "terrain.brush.z",
            "terrain.brush.z",
            &host
                .brush_z()
                .map(|value| format!("{value:.2}"))
                .unwrap_or_default(),
            84.0,
        ))
        .with_child(number_field(
            palette,
            "terrain.brush.radius",
            "terrain.brush.radius",
            &format!("{:.2}", host.radius_m()),
            84.0,
        ))
        .with_child(number_field(
            palette,
            "terrain.brush.strength",
            "terrain.brush.strength",
            &format!("{:.2}", host.strength()),
            84.0,
        ));
    section = section.with_child(position);
    section = section.with_child(crate::panels::terrain_overlay::build_brush_details(
        palette,
        &view.brush,
    ));
    match tool {
        TerrainTool::Noise => {
            let sculpt = view.sculpt;
            let mut noise = row("terrain.sculpt.noise", 44.0);
            noise = noise
                .with_child(number_field(
                    palette,
                    "terrain.brush.amplitude",
                    "terrain.brush.amplitude",
                    &format!("{:.2}", sculpt.noise_amplitude_m()),
                    96.0,
                ))
                .with_child(number_field(
                    palette,
                    "terrain.brush.frequency",
                    "terrain.brush.frequency",
                    &format!("{:.3}", sculpt.noise_frequency()),
                    96.0,
                ))
                .with_child(number_field(
                    palette,
                    "terrain.brush.noise_seed",
                    "terrain.brush.noise_seed",
                    &sculpt.noise_seed().to_string(),
                    96.0,
                ));
            section = section.with_child(noise);
        }
        TerrainTool::Terrace => {
            section = section.with_child(number_field(
                palette,
                "terrain.brush.terrace_step",
                "terrain.brush.terrace_step",
                &format!("{:.2}", view.sculpt.terrace_step_m()),
                0.0,
            ));
        }
        TerrainTool::Erosion => {
            section = section.with_child(note_line(
                palette,
                "terrain.sculpt.erosion.hint",
                "terrain.sculpt.erosion_hint",
            ));
        }
        _ => {}
    }
    if tool == TerrainTool::Flatten {
        section = section.with_child(number_field(
            palette,
            "terrain.brush.target",
            "terrain.brush.target",
            &host
                .target_height_m()
                .map(|value| format!("{value:.2}"))
                .unwrap_or_default(),
            0.0,
        ));
    }

    let mut actions = row("terrain.sculpt.actions", 28.0);
    actions = actions
        .with_child(action_button(
            "terrain.brush.sculpt",
            "terrain.brush.sculpt",
            "terrain.panel.sculpt",
            palette,
            !runtime.project_open,
            78.0,
        ))
        .with_child(
            UiNode::toggle(
                "terrain.brush.dry-run",
                UiToggle::new("terrain.brush.dry-run", host.dry_run()),
            )
            .with_class("terrain-toggle")
            .with_text_key("terrain.bake.dry_run")
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_layout(UiLayout::fixed(112.0, 24.0).with_text_safe_area(true))
            .with_accessibility_label_key("terrain.bake.dry_run"),
        );
    section = section.with_child(actions);
    let mut exit = row("terrain.sculpt.exit.row", 28.0);
    exit = exit.with_child(action_button(
        "terrain.sculpt.exit",
        "terrain.sculpt.exit",
        "terrain.sculpt.exit",
        palette,
        !runtime.project_open,
        92.0,
    ));
    section = section.with_child(exit);
    section = section.with_child(note_line(
        palette,
        "terrain.brush.auto-hint",
        "terrain.brush.auto",
    ));
    section = section.with_child(brush_stats(palette, host, language));
    section
}

fn measure_block(
    palette: StudioUiPalette,
    measure: &TerrainMeasureState,
    language: Language,
) -> UiNode {
    let tokens = palette.tokens();
    let mut block = column("terrain.measure");
    block = block.with_child(section_title(
        palette,
        "terrain.measure.title",
        "terrain.measure.title",
    ));
    if measure.points().is_empty() {
        block = block.with_child(note_line(
            palette,
            "terrain.measure.empty",
            "terrain.measure.empty",
        ));
    }
    for (index, point) in measure.points().iter().enumerate() {
        let label = if index == 0 {
            "terrain.measure.point1"
        } else {
            "terrain.measure.point2"
        };
        block = block.with_child(stat_line(
            palette,
            &format!("terrain.measure.point.{index}"),
            &format!(
                "{}: {:.2}, {:.2}, {:.2} m",
                t(label, language),
                point.local[0],
                point.local[1],
                point.local[2]
            ),
        ));
    }
    if let Some(report) = measure.report() {
        block = block.with_child(stat_line(
            palette,
            "terrain.measure.distance",
            &format!(
                "{}: {:.2} m",
                t("terrain.measure.distance", language),
                report.distance_m
            ),
        ));
        block = block.with_child(stat_line(
            palette,
            "terrain.measure.delta",
            &format!(
                "{}: {:.2}, {:.2}, {:.2} m",
                t("terrain.measure.delta", language),
                report.delta_m[0],
                report.delta_m[1],
                report.delta_m[2]
            ),
        ));
    } else if measure.points().len() == 1 {
        block = block.with_child(note_line(
            palette,
            "terrain.measure.pick_second",
            "terrain.measure.pick_second",
        ));
    }
    if let Some(error) = measure.error() {
        block = block.with_child(
            UiNode::new("terrain.measure.error", UiNodeKind::Label)
                .with_text_value(error.to_string())
                .with_text_style(UiTextStyle::body(tokens.danger))
                .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
        );
    }
    block = block.with_child(
        action_button(
            "terrain.measure.clear",
            "terrain.measure.clear",
            "terrain.panel.measure.clear",
            palette,
            false,
            86.0,
        )
        .with_layout(UiLayout::fixed(86.0, 26.0)),
    );
    block
}

fn paint_section(
    palette: StudioUiPalette,
    view: &TerrainPanelView<'_>,
    tool: TerrainTool,
    width: f32,
    language: Language,
) -> UiNode {
    let host = view.host;
    let tokens = palette.tokens();
    let runtime = host.runtime();
    let mut section = column("terrain.paint.section");
    section = section.with_child(build_paint_modes(palette, host.paint_eraser()));
    section = section.with_child(crate::panels::terrain_overlay::build_brush_details(
        palette,
        &view.brush,
    ));
    section = section.with_child(section_title(
        palette,
        "terrain.paint.stack.title",
        "terrain.paint.stack",
    ));
    section = section.with_child(build_layer_stack(
        palette,
        &runtime.layers,
        host.layer_stack(),
        host.layer(),
        width,
    ));
    if runtime.summary.is_some() && runtime.layers.is_empty() {
        section = section.with_child(action_button(
            "terrain.paint.install-starter",
            "terrain.paint.install_starter",
            "terrain.panel.paint.install-starter",
            palette,
            false,
            182.0,
        ));
    }
    section = section.with_child(build_auto_rules(palette, &runtime.auto_rules, language));

    let mut actions = row("terrain.paint.actions", 28.0);
    actions = actions
        .with_child(action_button(
            "terrain.brush.paint",
            "terrain.brush.paint",
            "terrain.panel.paint",
            palette,
            !runtime.project_open || runtime.layers.is_empty() || host.paint_eraser(),
            78.0,
        ))
        .with_child(
            UiNode::toggle(
                "terrain.brush.dry-run",
                UiToggle::new("terrain.brush.dry-run", host.dry_run()),
            )
            .with_class("terrain-toggle")
            .with_text_key("terrain.bake.dry_run")
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_layout(UiLayout::fixed(112.0, 24.0).with_text_safe_area(true))
            .with_accessibility_label_key("terrain.bake.dry_run"),
        );
    section = section.with_child(actions);
    if tool == TerrainTool::PaintLayer {
        section = section.with_child(note_line(
            palette,
            "terrain.paint.tool.hint",
            "terrain.paint.tool_hint",
        ));
    }
    section = section.with_child(brush_stats(palette, host, language));
    section
}

fn region_section(
    palette: StudioUiPalette,
    view: &TerrainPanelView<'_>,
    width: f32,
    language: Language,
) -> UiNode {
    let host = view.host;
    let mut draft = crate::terrain_workspace::TerrainRegionDraft::new(
        host.region_shape(),
        host.region_bounds(),
    );
    for point in view.region_points {
        draft.push_point(*point);
    }
    let mut section = column("terrain.region.section");
    section = section.with_child(build_region_body(
        palette,
        &draft,
        &host.runtime().regions,
        host.region_selection(),
        width,
        language,
    ));
    section
}

fn debug_section(palette: StudioUiPalette, host: &TerrainPanelHost, language: Language) -> UiNode {
    let tokens = palette.tokens();
    let runtime = host.runtime();
    let mut section = column("terrain.debug.section");
    for key in crate::terrain_authoring::TerrainDebugFlags::ALL {
        let value = runtime.debug.get(key).unwrap_or(false);
        section = section.with_child(
            UiNode::toggle(key, UiToggle::new(key, value))
                .with_class("terrain-toggle")
                .with_text_key(key)
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 25.0).fill_width())
                .with_accessibility_label_key(key)
                .with_accessibility_checked(value),
        );
    }
    if runtime.debug.pages {
        let pages = runtime.summary.as_ref().map_or_else(
            || t("terrain.debug.no_pages", language),
            |summary| {
                format!(
                    "{}: {} / {}",
                    t("terrain.debug.coverage", language),
                    summary.height_pages + summary.layer_pages,
                    summary.expected_height_pages + summary.expected_layer_pages
                )
            },
        );
        section = section.with_child(stat_line(palette, "terrain.debug.pages.line", &pages));
    }
    if runtime.debug.heights {
        if let Some(operation) = runtime.last_operation.as_ref() {
            if let (Some(min), Some(max)) = (operation.min_height_m, operation.max_height_m) {
                section = section.with_child(stat_line(
                    palette,
                    "terrain.debug.heights.line",
                    &format!(
                        "{}: {:.2}..{:.2} m",
                        t("terrain.debug.height_range", language),
                        min,
                        max
                    ),
                ));
            }
        }
    }
    if runtime.debug.brush {
        section = section.with_child(stat_line(
            palette,
            "terrain.debug.brush.line",
            &format!(
                "{}: {} / {}",
                t("terrain.brush.affected", language),
                runtime.brush_chunks,
                TERRAIN_COMMAND_DEFAULT_MAX_CHUNKS
            ),
        ));
    }
    if runtime.debug.roads {
        section = section.with_child(stat_line(
            palette,
            "terrain.debug.roads.line",
            &format!(
                "{}: {}",
                t("terrain.road.count", language),
                runtime.roads.len()
            ),
        ));
    }
    section = section.with_child(note_line(
        palette,
        "terrain.debug.viewport-gap",
        "terrain.debug.viewport_gap",
    ));
    section
}

fn summary_block(palette: StudioUiPalette, host: &TerrainPanelHost, language: Language) -> UiNode {
    let tokens = palette.tokens();
    let runtime = host.runtime();
    let Some(summary) = runtime.summary.as_ref() else {
        return UiNode::new("terrain.asset.summary.empty", UiNodeKind::Label)
            .with_text_key("terrain.asset.summary")
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_layout(UiLayout::fixed(0.0, 20.0).fill_width());
    };
    let mut block = column("terrain.asset.summary");
    block = block.with_child(
        UiNode::new("terrain.asset.summary.line", UiNodeKind::Label)
            .with_text_value(format!(
                "{} m \u{00b7} {}x{} chunks \u{00b7} {} LOD \u{00b7} {} layers",
                summary.size_m,
                summary.chunks_per_side,
                summary.chunks_per_side,
                summary.max_lod,
                summary.layer_count
            ))
            .with_text_style(UiTextStyle::button(tokens.text))
            .with_text_overflow(UiTextOverflow::Ellipsis)
            .with_layout(UiLayout::fixed(0.0, 20.0).fill_width())
            .with_tooltip_value(summary.reference.clone()),
    );
    block = block.with_child(
        UiNode::new("terrain.asset.summary.pages", UiNodeKind::Label)
            .with_text_value(format!(
                "{}: {} / {}   {}: {}",
                t("terrain.asset.pages", language),
                summary.height_pages + summary.layer_pages,
                summary.expected_height_pages + summary.expected_layer_pages,
                t("terrain.asset.bytes", language),
                summary.page_bytes
            ))
            .with_text_style(UiTextStyle::body(tokens.text_muted))
            .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
    );
    block = block.with_child(
        UiNode::new("terrain.asset.summary.missing", UiNodeKind::Label)
            .with_text_value(format!(
                "{}: {} height / {} layer",
                t("terrain.asset.missing", language),
                summary.missing_height_pages,
                summary.missing_layer_pages
            ))
            .with_text_style(UiTextStyle::body(if summary.missing_height_pages > 0 {
                tokens.warning
            } else {
                tokens.text_muted
            }))
            .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
    );
    block
}

fn brush_stats(palette: StudioUiPalette, host: &TerrainPanelHost, language: Language) -> UiNode {
    let tokens = palette.tokens();
    let operation = host.runtime().last_operation.as_ref();
    let mut block = column("terrain.brush.stats");
    block = block.with_child(
        UiNode::new("terrain.brush.stats.title", UiNodeKind::Label)
            .with_text_key("terrain.brush.stats")
            .with_text_style(UiTextStyle::button(tokens.text))
            .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
    );
    if let Some(operation) = operation {
        block = block.with_child(
            UiNode::new("terrain.brush.stats.values", UiNodeKind::Label)
                .with_text_value(format!(
                    "{}: {}   {}: {}   {}: {}",
                    t("terrain.brush.affected", language),
                    operation.chunks,
                    t("terrain.brush.samples", language),
                    operation.samples,
                    t("terrain.brush.changed", language),
                    operation.changed_samples
                ))
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_text_overflow(UiTextOverflow::Ellipsis)
                .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
        );
        block = block.with_child(
            UiNode::new("terrain.brush.stats.meta", UiNodeKind::Label)
                .with_text_value(format!(
                    "{} \u{00b7} {} page(s) \u{00b7} {} bytes",
                    operation.message, operation.pages, operation.bytes
                ))
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
        );
    } else {
        block = block.with_child(
            UiNode::new("terrain.brush.stats.empty", UiNodeKind::Label)
                .with_text_key("terrain.brush.stats.empty")
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 18.0).fill_width()),
        );
    }
    block
}

fn bake_status(palette: StudioUiPalette, host: &TerrainPanelHost, language: Language) -> UiNode {
    let tokens = palette.tokens();
    let runtime = host.runtime();
    let mut line =
        UiNode::new("terrain.bake.status-row", UiNodeKind::Panel).with_layout(UiLayout {
            flow: UiFlow::Row,
            align_items: UiAlign::Center,
            gap: 10.0,
            ..UiLayout::fixed(0.0, 22.0).with_width_mode(UiSizeMode::Fill)
        });
    line = line.with_child(
        UiNode::new("terrain.bake.status", UiNodeKind::Label)
            .with_text_value(t(status_key(runtime.status), language))
            .with_text_style(UiTextStyle::button(status_color(runtime.status, tokens)))
            .with_layout(UiLayout::fixed(84.0, 20.0).with_text_safe_area(true)),
    );
    if runtime.status == TerrainJobStatus::Running {
        line = line
            .with_child(
                UiNode::new("terrain.bake.phase", UiNodeKind::Label)
                    .with_text_value(t(super::phase_key(runtime.phase), language))
                    .with_text_style(UiTextStyle::body(tokens.text_muted))
                    .with_layout(UiLayout::fixed(84.0, 20.0)),
            )
            .with_child(
                UiNode::new("terrain.bake.progress", UiNodeKind::Label)
                    .with_text_value(format!(
                        "{} {:.0}% ({}/{})",
                        t("terrain.bake.progress", language),
                        runtime.progress * 100.0,
                        runtime.pages_done,
                        runtime.page_count
                    ))
                    .with_text_style(UiTextStyle::body(tokens.text_muted))
                    .with_layout(UiLayout::fixed(0.0, 20.0).fill_width().grow(1.0)),
            );
    } else if runtime.elapsed_ms > 0 {
        line = line.with_child(
            UiNode::new("terrain.bake.elapsed", UiNodeKind::Label)
                .with_text_value(format!(
                    "{} {}",
                    t("terrain.bake.elapsed", language),
                    format_elapsed(runtime.elapsed_ms)
                ))
                .with_text_style(UiTextStyle::body(tokens.text_muted))
                .with_layout(UiLayout::fixed(0.0, 20.0).fill_width().grow(1.0)),
        );
    }
    line
}

fn format_elapsed(elapsed_ms: u64) -> String {
    if elapsed_ms < 1000 {
        format!("{elapsed_ms} ms")
    } else {
        format!("{:.2} s", elapsed_ms as f32 / 1000.0)
    }
}
