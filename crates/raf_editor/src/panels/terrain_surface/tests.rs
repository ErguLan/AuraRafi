//! Focused UI tests for the Terrain workspace surfaces.

use super::*;
use crate::panels::terrain_overlay::{
    TERRAIN_BRUSH_BAR_LOCALE_KEYS, TERRAIN_TOOL_SHELF_LOCALE_KEYS,
};
use crate::terrain_workspace::{
    TerrainMeasureState, TerrainSculptSettings, TerrainThumbnailCache, TerrainTool,
};

/// Every locale key the Terrain workspace presents.
pub const TERRAIN_WORKSPACE_LOCALE_KEYS: &[&str] = &[
    "terrain.tab",
    "terrain.section.asset",
    "terrain.section.sculpt",
    "terrain.section.paint",
    "terrain.section.region",
    "terrain.section.debug",
    "terrain.asset.path",
    "terrain.asset.path_hint",
    "terrain.asset.seed",
    "terrain.asset.lod",
    "terrain.asset.view_distance",
    "terrain.asset.size",
    "terrain.asset.chunk_size",
    "terrain.asset.resolution",
    "terrain.asset.height_scale",
    "terrain.asset.base_height",
    "terrain.asset.create",
    "terrain.asset.refresh",
    "terrain.asset.apply_node",
    "terrain.asset.overwrite",
    "terrain.asset.unavailable",
    "terrain.asset.summary",
    "terrain.asset.pages",
    "terrain.asset.bytes",
    "terrain.asset.missing",
    "terrain.asset.generator",
    "terrain.presets",
    "terrain.preset.loading",
    "terrain.preset.failed",
    "terrain.preset.mountain",
    "terrain.preset.hill",
    "terrain.preset.plateau",
    "terrain.preset.crater",
    "terrain.preset.valley",
    "terrain.preset.river",
    "terrain.preset.cliff",
    "terrain.preset.island",
    "terrain.preset.plain",
    "terrain.preset.flat_road",
    "terrain.preset.desc.mountain",
    "terrain.preset.desc.hill",
    "terrain.preset.desc.plateau",
    "terrain.preset.desc.crater",
    "terrain.preset.desc.valley",
    "terrain.preset.desc.river",
    "terrain.preset.desc.cliff",
    "terrain.preset.desc.island",
    "terrain.preset.desc.plain",
    "terrain.preset.desc.flat_road",
    "terrain.status.idle",
    "terrain.status.running",
    "terrain.status.success",
    "terrain.status.error",
    "terrain.status.cancelled",
    "terrain.phase.queued",
    "terrain.phase.loading",
    "terrain.phase.baking",
    "terrain.phase.finalizing",
    "terrain.bake.run",
    "terrain.bake.all",
    "terrain.bake.radius",
    "terrain.bake.cancel",
    "terrain.bake.progress",
    "terrain.bake.elapsed",
    "terrain.bake.dry_run",
    "terrain.brush.mode.raise",
    "terrain.brush.mode.lower",
    "terrain.brush.mode.smooth",
    "terrain.brush.mode.flatten",
    "terrain.brush.mode.noise",
    "terrain.brush.mode.erode",
    "terrain.brush.mode.terrace",
    "terrain.brush.mode.paint_layer",
    "terrain.brush.x",
    "terrain.brush.z",
    "terrain.brush.auto",
    "terrain.brush.radius",
    "terrain.brush.strength",
    "terrain.brush.amplitude",
    "terrain.brush.frequency",
    "terrain.brush.noise_seed",
    "terrain.brush.terrace_step",
    "terrain.brush.target",
    "terrain.brush.layer",
    "terrain.brush.no_layers",
    "terrain.brush.sculpt",
    "terrain.brush.paint",
    "terrain.brush.stats",
    "terrain.brush.stats.empty",
    "terrain.brush.affected",
    "terrain.brush.samples",
    "terrain.brush.changed",
    "terrain.sculpt.tool",
    "terrain.sculpt.brush_hint",
    "terrain.sculpt.erosion_hint",
    "terrain.measure.title",
    "terrain.measure.empty",
    "terrain.measure.pick_second",
    "terrain.measure.point1",
    "terrain.measure.point2",
    "terrain.measure.distance",
    "terrain.measure.delta",
    "terrain.measure.clear",
    "terrain.paint.weight",
    "terrain.paint.eraser",
    "terrain.paint.fill",
    "terrain.paint.pending",
    "terrain.paint.auto_rules",
    "terrain.paint.auto_rules.empty",
    "terrain.paint.auto_rule",
    "terrain.paint.stack",
    "terrain.paint.layer",
    "terrain.paint.tool_hint",
    "terrain.layer.visible",
    "terrain.layer.lock",
    "terrain.region.shape",
    "terrain.region.shape.rectangle",
    "terrain.region.shape.polygon",
    "terrain.region.shape.lasso",
    "terrain.region.capture_hint",
    "terrain.region.points",
    "terrain.region.points_hint",
    "terrain.region.points_apply",
    "terrain.region.cancel",
    "terrain.region.pending",
    "terrain.region.bounds",
    "terrain.region.bounds_hint",
    "terrain.region.min_x",
    "terrain.region.min_z",
    "terrain.region.max_x",
    "terrain.region.max_z",
    "terrain.region.apply",
    "terrain.region.split",
    "terrain.region.merge",
    "terrain.region.resize",
    "terrain.region.move",
    "terrain.region.list",
    "terrain.region.list.empty",
    "terrain.region.locked",
    "terrain.region.visible",
    "terrain.region.hidden",
    "terrain.hierarchy",
    "terrain.hierarchy.empty",
    "terrain.hierarchy.root",
    "terrain.hierarchy.root_hint",
    "terrain.hierarchy.root_badge",
    "terrain.save.idle",
    "terrain.save.saving",
    "terrain.save.saved",
    "terrain.save.failed",
    "terrain.error.label",
    "terrain.error.none",
    "terrain.error.no_project",
    "terrain.error.path_required",
    "terrain.warning.label",
];

fn find_node<'a>(node: &'a UiNode, id: &str) -> Option<&'a UiNode> {
    if node.id == id {
        return Some(node);
    }
    node.children
        .iter()
        .find_map(|candidate| find_node(candidate, id))
}

fn child<'a>(node: &'a UiNode, id: &str) -> &'a UiNode {
    find_node(node, id).unwrap_or_else(|| panic!("missing node {id}"))
}

fn view<'a>(
    host: &'a TerrainPanelHost,
    tool: TerrainTool,
    cache: &'a TerrainThumbnailCache,
    measure: &'a TerrainMeasureState,
    sculpt: &'a TerrainSculptSettings,
) -> TerrainPanelView<'a> {
    TerrainPanelView {
        host,
        tool,
        thumbnails: cache,
        region_points: &[],
        measure,
        sculpt,
        brush: Default::default(),
        language: Language::English,
    }
}

fn panel(host: &TerrainPanelHost, tool: TerrainTool) -> UiSurface {
    let cache = TerrainThumbnailCache::default();
    let measure = TerrainMeasureState::default();
    let sculpt = TerrainSculptSettings::default();
    let view = view(host, tool, &cache, &measure, &sculpt);
    build_terrain_surface(StudioUiPalette::IndustrialDark, &view, 900.0, 320.0)
}

#[test]
fn terrain_panel_builds_every_section() {
    let mut host = TerrainPanelHost::default();
    for section in TerrainPanelSection::ALL {
        host.set_section(section);
        let surface = panel(&host, TerrainTool::Raise);
        assert!(find_node(&surface.root, "terrain.panel.root").is_some());
        assert!(find_node(
            &surface.root,
            &format!("terrain.panel.section.{}", section.slug())
        )
        .is_some());
    }
}

#[test]
fn terrain_panel_shows_the_active_tool_in_the_header() {
    let host = TerrainPanelHost::default();
    let surface = panel(&host, TerrainTool::Flatten);
    let tool = child(&surface.root, "terrain.panel.tool");
    assert_eq!(
        tool.text_value.as_deref(),
        Some(t("terrain.tool.flatten", Language::English).as_str())
    );
}

#[test]
fn terrain_panel_reports_the_bake_status_without_faking_progress() {
    let mut host = TerrainPanelHost::default();
    let surface = panel(&host, TerrainTool::Select);
    let status = child(&surface.root, "terrain.bake.status");
    assert_eq!(
        status.text_value.as_deref(),
        Some(t("terrain.status.idle", Language::English).as_str())
    );
    assert!(find_node(&surface.root, "terrain.bake.progress").is_none());
}

#[test]
fn terrain_preset_cards_show_a_loading_state_until_the_preview_is_ready() {
    let host = TerrainPanelHost::default();
    let mut cache = TerrainThumbnailCache::default();
    cache.request("mountain");
    let measure = TerrainMeasureState::default();
    let sculpt = TerrainSculptSettings::default();
    let view = view(
        &host,
        TerrainTool::Select,
        &cache,
        &measure,
        &sculpt,
    );
    let surface = build_terrain_surface(StudioUiPalette::IndustrialDark, &view, 900.0, 320.0);
    assert!(find_node(&surface.root, "terrain.preset.loading.mountain").is_some());
    assert!(find_node(&surface.root, "terrain.preset.image.mountain").is_none());
}

#[test]
fn terrain_preset_cards_show_the_generated_preview() {
    let host = TerrainPanelHost::default();
    let mut cache = TerrainThumbnailCache::default();
    cache.insert_ready(
        "mountain",
        "editor.terrain.preset.mountain.00000000000000aa",
        0xaa,
    );
    let measure = TerrainMeasureState::default();
    let sculpt = TerrainSculptSettings::default();
    let view = view(
        &host,
        TerrainTool::Select,
        &cache,
        &measure,
        &sculpt,
    );
    let surface = build_terrain_surface(StudioUiPalette::IndustrialDark, &view, 900.0, 320.0);
    assert!(find_node(&surface.root, "terrain.preset.image.mountain").is_some());
}

#[test]
fn measure_section_reports_the_two_real_hits() {
    let mut host = TerrainPanelHost::default();
    host.set_section(TerrainPanelSection::Sculpt);
    let cache = TerrainThumbnailCache::default();
    let mut measure = TerrainMeasureState::default();
    measure.push_point(crate::terrain_workspace::TerrainMeasurePoint::new([
        1.0, 2.0, 3.0,
    ]));
    measure.push_point(crate::terrain_workspace::TerrainMeasurePoint::new([
        4.0, 2.0, 7.0,
    ]));
    let sculpt = TerrainSculptSettings::default();
    let view = view(&host, TerrainTool::Measure, &cache, &measure, &sculpt);
    let surface = build_terrain_surface(StudioUiPalette::IndustrialDark, &view, 900.0, 320.0);
    let distance = child(&surface.root, "terrain.measure.distance");
    assert!(distance
        .text_value
        .as_deref()
        .is_some_and(|text| text.contains('5')));
    assert!(find_node(&surface.root, "terrain.measure.point.1").is_some());
}

#[test]
fn polygon_capture_shows_apply_and_cancel() {
    let mut host = TerrainPanelHost::default();
    host.set_section(TerrainPanelSection::Region);
    host.set_region_shape(crate::terrain_workspace::TerrainRegionShapeKind::Polygon);
    let surface = panel(&host, TerrainTool::Region);
    assert!(find_node(&surface.root, "terrain.region.points.apply").is_some());
    assert!(find_node(&surface.root, "terrain.region.points.cancel").is_some());
    assert!(find_node(&surface.root, "terrain.region.points.hint").is_some());
}

#[test]
fn every_domain_preset_has_a_card() {
    let host = TerrainPanelHost::default();
    let surface = panel(&host, TerrainTool::Select);
    let presets = crate::terrain_workspace::presets();
    assert_eq!(presets.len(), 10);
    for preset in presets {
        assert!(
            find_node(&surface.root, &format!("terrain.preset.card.{}", preset.id)).is_some(),
            "missing preset card {}",
            preset.id
        );
    }
}

#[test]
fn terrain_locale_keys_exist_in_english_and_spanish() {
    let mut keys: Vec<&str> = TERRAIN_WORKSPACE_LOCALE_KEYS.to_vec();
    keys.extend_from_slice(TERRAIN_TOOL_SHELF_LOCALE_KEYS);
    keys.extend_from_slice(TERRAIN_BRUSH_BAR_LOCALE_KEYS);
    for key in keys {
        let english = t(key, Language::English);
        let spanish = t(key, Language::Spanish);
        assert_ne!(&english, key, "missing English locale key {key}");
        assert_ne!(&spanish, key, "missing Spanish locale key {key}");
    }
}

#[test]
fn every_terrain_tool_has_a_localized_name_and_description() {
    for tool in TerrainTool::ALL {
        assert_ne!(
            t(tool.label_key(), Language::English).as_str(),
            tool.label_key(),
            "missing tool label"
        );
        assert_ne!(
            t(tool.description_key(), Language::English).as_str(),
            tool.description_key(),
            "missing tool description"
        );
    }
}
