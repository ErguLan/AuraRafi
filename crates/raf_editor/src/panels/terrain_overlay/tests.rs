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
fn noise_and_terrace_show_their_mode_parameters() {
    let mut state = state_with(TerrainTool::Noise);
    let surface = build_terrain_overlay_surface(StudioUiPalette::IndustrialDark, &state);
    assert!(find_node(&surface.root, "terrain.brush.amplitude").is_some());
    assert!(find_node(&surface.root, "terrain.brush.frequency").is_some());
    assert!(find_node(&surface.root, "terrain.brush.noise_seed").is_some());
    state.tool = TerrainTool::Terrace;
    let surface = build_terrain_overlay_surface(StudioUiPalette::IndustrialDark, &state);
    assert!(find_node(&surface.root, "terrain.brush.terrace_step").is_some());
}

#[test]
fn the_brush_bar_renders_the_falloff_curve_and_the_brush_controls() {
    let state = state_with(TerrainTool::Raise);
    let surface = build_terrain_overlay_surface(StudioUiPalette::IndustrialDark, &state);
    assert!(find_node(&surface.root, "terrain.brush.size").is_some());
    assert!(find_node(&surface.root, "terrain.brush.strength").is_some());
    assert!(find_node(&surface.root, "terrain.brush.spacing").is_some());
    assert!(find_node(&surface.root, "terrain.brush.symmetry_x").is_some());
    assert!(find_node(&surface.root, "terrain.brush.symmetry_z").is_some());
    assert!(find_node(&surface.root, "terrain.brush.snap").is_some());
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
