//! Focused UI tests for the Terrain viewport overlay.

use super::*;
use crate::terrain_workspace::TerrainTool;

fn find_node<'a>(node: &'a UiNode, id: &str) -> Option<&'a UiNode> {
    if node.id == id {
        return Some(node);
    }
    node.children
        .iter()
        .find_map(|candidate| find_node(candidate, id))
}

fn state_with(tool: TerrainTool) -> TerrainOverlayState {
    TerrainOverlayState {
        tool,
        section: crate::terrain_workspace::TerrainPanelSection::Sculpt,
        sculpt_active: true,
        ..TerrainOverlayState::default()
    }
}

#[test]
fn the_overlay_shows_the_shelf_while_sculpting_and_the_bar_on_sculpt_sections() {
    let mut state = state_with(TerrainTool::Raise);
    state.section = crate::terrain_workspace::TerrainPanelSection::Asset;
    state.sculpt_active = false;
    let surface = build_terrain_overlay_surface(StudioUiPalette::IndustrialDark, &state);
    assert!(find_node(&surface.root, "terrain.tool.shelf").is_none());
    state.sculpt_active = true;
    let surface = build_terrain_overlay_surface(StudioUiPalette::IndustrialDark, &state);
    assert!(find_node(&surface.root, "terrain.tool.shelf").is_some());
    assert!(find_node(&surface.root, "terrain.brush.bar").is_none());
    state.section = crate::terrain_workspace::TerrainPanelSection::Sculpt;
    state.sculpt_active = false;
    let surface = build_terrain_overlay_surface(StudioUiPalette::IndustrialDark, &state);
    assert!(find_node(&surface.root, "terrain.tool.shelf").is_some());
    assert!(find_node(&surface.root, "terrain.brush.bar").is_some());
}

#[test]
fn the_tool_shelf_exposes_every_tool() {
    let state = state_with(TerrainTool::Raise);
    let surface = build_terrain_overlay_surface(StudioUiPalette::IndustrialDark, &state);
    for tool in TerrainTool::ALL {
        assert!(
            find_node(
                &surface.root,
                &format!("terrain.tool.button.{}", tool.slug())
            )
            .is_some(),
            "missing tool button for {tool:?}"
        );
    }
}

#[test]
fn the_active_tool_is_the_only_marked_tool() {
    let state = state_with(TerrainTool::Flatten);
    let surface = build_terrain_overlay_surface(StudioUiPalette::IndustrialDark, &state);
    let active = find_node(&surface.root, "terrain.tool.button.flatten").unwrap();
    assert!(active.classes.iter().any(|class| class == "terrain-tool-active"));
    let other = find_node(&surface.root, "terrain.tool.button.raise").unwrap();
    assert!(!other.classes.iter().any(|class| class == "terrain-tool-active"));
}

#[test]
fn every_tool_button_has_a_click_binding() {
    let state = state_with(TerrainTool::Raise);
    let surface = build_terrain_overlay_surface(StudioUiPalette::IndustrialDark, &state);
    for tool in [
        TerrainTool::Raise,
        TerrainTool::Noise,
        TerrainTool::Erosion,
        TerrainTool::Terrace,
        TerrainTool::Region,
        TerrainTool::Measure,
    ] {
        let button =
            find_node(&surface.root, &format!("terrain.tool.button.{}", tool.slug())).unwrap();
        assert!(
            !button.event_handlers.is_empty(),
            "{tool:?} must be actionable"
        );
    }
}

#[test]
fn mode_parameters_live_in_the_dock_instead_of_the_viewport_bar() {
    let mut state = state_with(TerrainTool::Noise);
    let surface = build_terrain_overlay_surface(StudioUiPalette::IndustrialDark, &state);
    assert!(find_node(&surface.root, "terrain.brush.amplitude").is_none());
    assert!(find_node(&surface.root, "terrain.brush.frequency").is_none());
    assert!(find_node(&surface.root, "terrain.brush.noise_seed").is_none());
    state.tool = TerrainTool::Terrace;
    let surface = build_terrain_overlay_surface(StudioUiPalette::IndustrialDark, &state);
    assert!(find_node(&surface.root, "terrain.brush.terrace_step").is_none());
}

#[test]
fn the_brush_bar_renders_the_falloff_curve_and_the_brush_controls() {
    let state = state_with(TerrainTool::Raise);
    let surface = build_terrain_overlay_surface(StudioUiPalette::IndustrialDark, &state);
    assert!(find_node(&surface.root, "terrain.brush.size").is_some());
    assert!(find_node(&surface.root, "terrain.brush.bar.strength").is_some());
    assert!(find_node(&surface.root, "terrain.brush.spacing").is_none());
    let details = build_brush_details(StudioUiPalette::IndustrialDark, &state.brush);
    assert!(find_node(&details, "terrain.brush.spacing").is_some());
    assert!(find_node(&details, "terrain.brush.symmetry_x").is_some());
    assert!(find_node(&details, "terrain.brush.symmetry_z").is_some());
    assert!(find_node(&details, "terrain.brush.snap").is_some());
    assert!(find_node(&surface.root, "terrain.brush.undo").is_some());
    assert!(find_node(&surface.root, "terrain.brush.redo").is_some());
    assert!(find_node(&surface.root, "terrain.brush.save").is_some());
    for falloff in ["linear", "smooth", "sharp"] {
        assert!(
            find_node(
                &surface.root,
                &format!("terrain.brush.falloff.{falloff}")
            )
            .is_some(),
            "missing falloff {falloff}"
        );
    }
}

#[test]
fn the_brush_cursor_is_hidden_without_a_terrain_hit() {
    let state = state_with(TerrainTool::Raise);
    let surface = build_terrain_overlay_surface(StudioUiPalette::IndustrialDark, &state);
    assert!(find_node(&surface.root, "terrain.brush.cursor.group").is_none());
}

fn sample_cursor() -> crate::terrain_workspace::TerrainBrushCursor {
    TerrainBrushCursor {
        center: [120.0, 80.0],
        outer_radius_px: 30.0,
        inner_radius_px: 16.0,
        normal: [0.0, 1.0, 0.0],
        tool: TerrainTool::Raise,
        radius_m: 2.0,
        snapped: false,
        outer_footprint: [[0.0; 2]; crate::terrain_workspace::TERRAIN_CURSOR_OUTER_SAMPLES],
        outer_footprint_len: 0,
        inner_footprint: [[0.0; 2]; crate::terrain_workspace::TERRAIN_CURSOR_INNER_SAMPLES],
        inner_footprint_len: 0,
        off_region: false,
        stamp_preset: None,
    }
}

#[test]
fn the_cursor_layer_paints_only_the_projected_hit() {
    let language = raf_core::config::Language::English;
    let surface = build_terrain_cursor_surface(
        StudioUiPalette::IndustrialDark,
        Some(&sample_cursor()),
        language,
    );
    assert!(find_node(&surface.root, "terrain.brush.cursor.group").is_some());
    let empty =
        build_terrain_cursor_surface(StudioUiPalette::IndustrialDark, None, language);
    assert!(find_node(&empty.root, "terrain.brush.cursor.group").is_none());
}

#[test]
fn the_surface_cursor_draws_a_projected_footprint() {
    let language = raf_core::config::Language::English;
    let mut cursor = sample_cursor();
    cursor.outer_footprint_len = 4;
    cursor.outer_footprint[0] = [90.0, 70.0];
    cursor.outer_footprint[1] = [150.0, 72.0];
    cursor.outer_footprint[2] = [148.0, 96.0];
    cursor.outer_footprint[3] = [88.0, 94.0];
    cursor.inner_footprint_len = 4;
    cursor.inner_footprint[0] = [102.0, 76.0];
    cursor.inner_footprint[1] = [138.0, 77.0];
    cursor.inner_footprint[2] = [137.0, 90.0];
    cursor.inner_footprint[3] = [101.0, 89.0];
    cursor.stamp_preset = Some("mountain");
    let surface = build_terrain_cursor_surface(
        StudioUiPalette::IndustrialDark,
        Some(&cursor),
        language,
    );
    assert!(find_node(&surface.root, "terrain.brush.cursor.footprint.0.0").is_some());
    assert!(find_node(&surface.root, "terrain.brush.cursor.falloff.0.0").is_some());
    // The surface outline replaces the filled flat ring; it does not stack on
    // top of it.
    assert!(find_node(&surface.root, "terrain.brush.cursor.group").is_none());
}

#[test]
fn the_workbench_overlay_leaves_the_cursor_to_its_dedicated_layer() {
    let mut state = state_with(TerrainTool::Raise);
    state.cursor = Some(sample_cursor());
    let surface = build_terrain_overlay_surface(StudioUiPalette::IndustrialDark, &state);
    // The cursor moved to its own retained layer so a hover sample cannot
    // resubmit the workbench document.
    assert!(find_node(&surface.root, "terrain.brush.cursor.group").is_none());
    assert!(find_node(&surface.root, "terrain.tool.shelf").is_some());
}
