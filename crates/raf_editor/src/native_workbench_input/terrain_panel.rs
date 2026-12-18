use super::*;

use crate::terrain_panel::{TerrainBrushMode, TerrainSculptRequest};
use crate::terrain_workspace::{
    BrushPreset, TerrainPanelSection, TerrainRegionShapeKind, TerrainTool,
};
use raf_core::terrain::TerrainBrushFalloff;

impl NativeGameWorkbench {
    pub(super) fn handle_terrain_panel_command(
        &mut self,
        name: &str,
        intents: &mut Vec<NativeWorkbenchIntent>,
    ) -> bool {
        if let Some(slug) = name.strip_prefix("terrain.panel.section.") {
            if let Some(section) = TerrainPanelSection::ALL
                .iter()
                .copied()
                .find(|section| section.slug() == slug)
            {
                if self.terrain_panel.set_section(section) {
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                return true;
            }
        }
        if let Some(slug) = name.strip_prefix("terrain.panel.mode.") {
            if TerrainBrushMode::from_slug(slug).is_some() {
                if let Some(tool) = tool_for_sculpt_mode(slug) {
                    if self.terrain_workspace.set_tool(tool) {
                        self.terrain_workspace.enter_sculpt();
                    }
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                return true;
            }
        }
        if let Some(index) = name
            .strip_prefix("terrain.panel.layer.")
            .and_then(|index| index.parse::<usize>().ok())
        {
            if self.terrain_panel.set_layer(index) {
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            }
            return true;
        }
        if self.handle_terrain_workspace_command(name, intents) {
            return true;
        }
        match name {
            "terrain.panel.refresh" => {
                let reference = self.terrain_reference();
                self.terrain_panel.set_reference(reference.clone());
                intents.push(NativeWorkbenchIntent::Terrain(
                    crate::terrain_panel::TerrainPanelAction::Refresh { reference },
                ));
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            "terrain.panel.create" => {
                let reference = self.terrain_reference();
                intents.push(NativeWorkbenchIntent::Terrain(
                    crate::terrain_panel::TerrainPanelAction::Create {
                        reference,
                        seed: self
                            .control_u64("terrain.asset.seed")
                            .unwrap_or(self.terrain_panel.seed()),
                        size_m: self
                            .control_f32("terrain.asset.size")
                            .unwrap_or(self.terrain_panel.size_m()),
                        chunk_size_m: self
                            .control_f32("terrain.asset.chunk_size")
                            .unwrap_or(self.terrain_panel.chunk_size_m()),
                        resolution_m: self
                            .control_f32("terrain.asset.resolution")
                            .unwrap_or(self.terrain_panel.resolution_m()),
                        height_scale_m: self
                            .control_f32("terrain.asset.height_scale")
                            .unwrap_or(self.terrain_panel.height_scale_m()),
                        base_height_m: self
                            .control_f32("terrain.asset.base_height")
                            .unwrap_or(self.terrain_panel.base_height_m()),
                        overwrite: self.terrain_panel.overwrite(),
                    },
                ));
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            "terrain.panel.apply-node" => {
                let reference = self.terrain_reference();
                intents.push(NativeWorkbenchIntent::Terrain(
                    crate::terrain_panel::TerrainPanelAction::ApplyNode {
                        reference,
                        seed: self
                            .control_u64("terrain.asset.seed")
                            .unwrap_or(self.terrain_panel.seed()),
                        lod_bias: self
                            .control_f32("terrain.asset.lod")
                            .unwrap_or(self.terrain_panel.lod_bias()),
                        view_distance_m: self
                            .control_f32("terrain.asset.view_distance")
                            .unwrap_or(self.terrain_panel.view_distance_m()),
                    },
                ));
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            "terrain.panel.sculpt" => {
                if !self.terrain_workspace.tool().is_sculpting_tool() {
                    return true;
                }
                let reference = self.terrain_reference();
                intents.push(NativeWorkbenchIntent::Terrain(
                    crate::terrain_panel::TerrainPanelAction::Sculpt {
                        reference,
                        request: self.sculpt_request(),
                    },
                ));
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            "terrain.panel.paint.install-starter" => {
                intents.push(NativeWorkbenchIntent::Terrain(
                    crate::terrain_panel::TerrainPanelAction::InstallStarterPalette {
                        reference: self.terrain_reference(),
                    },
                ));
                true
            }
            "terrain.panel.paint" | "terrain.panel.paint.fill" => {
                let fill = name == "terrain.panel.paint.fill";
                let reference = self.terrain_reference();
                let region = if fill { self.active_region() } else { None };
                intents.push(NativeWorkbenchIntent::Terrain(
                    crate::terrain_panel::TerrainPanelAction::Paint {
                        reference,
                        x: self.control_f32("terrain.brush.x"),
                        z: self.control_f32("terrain.brush.z"),
                        radius: self
                            .control_f32("terrain.brush.radius")
                            .unwrap_or(self.terrain_workspace.brush().radius_m()),
                        strength: self
                            .control_f32("terrain.brush.strength")
                            .unwrap_or(self.terrain_workspace.brush().strength()),
                        layer: self.terrain_panel.layer(),
                        lod: self.terrain_panel.lod(),
                        dry_run: self.terrain_panel.dry_run(),
                        fill,
                        region,
                    },
                ));
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            "terrain.panel.bake" | "terrain.panel.bake-radius" => {
                let reference = self.terrain_reference();
                let radius = (name == "terrain.panel.bake-radius").then(|| {
                    self.control_f32("terrain.brush.radius")
                        .unwrap_or(self.terrain_panel.radius_m())
                });
                intents.push(NativeWorkbenchIntent::Terrain(
                    crate::terrain_panel::TerrainPanelAction::Bake {
                        reference,
                        x: self.control_f32("terrain.brush.x"),
                        z: self.control_f32("terrain.brush.z"),
                        radius,
                        lod: None,
                        dry_run: self.terrain_panel.dry_run(),
                    },
                ));
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            "terrain.panel.cancel" => {
                intents.push(NativeWorkbenchIntent::Terrain(
                    crate::terrain_panel::TerrainPanelAction::Cancel,
                ));
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            "terrain.panel.road.apply" => {
                let reference = self.terrain_reference();
                let json = self
                    .host
                    .session()
                    .interaction
                    .controls
                    .text("terrain.road.json")
                    .to_string();
                self.terrain_panel.set_road_json(json.clone());
                intents.push(NativeWorkbenchIntent::Terrain(
                    crate::terrain_panel::TerrainPanelAction::Road {
                        reference,
                        json,
                        dry_run: self.terrain_panel.dry_run(),
                    },
                ));
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            "terrain.panel.remove-root" => {
                if let Some(root) = self.terrain_root.clone() {
                    intents.push(NativeWorkbenchIntent::Terrain(
                        crate::terrain_panel::TerrainPanelAction::RemoveRoot {
                            reference: root.asset,
                            root_name: root.name,
                            confirmed: true,
                        },
                    ));
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                true
            }
            "terrain.panel.road.list" => {
                let reference = self.terrain_reference();
                intents.push(NativeWorkbenchIntent::Terrain(
                    crate::terrain_panel::TerrainPanelAction::Road {
                        reference,
                        json: "[{\"op\":\"list\"}]".to_string(),
                        dry_run: true,
                    },
                ));
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            _ => false,
        }
    }

    pub(super) fn handle_terrain_panel_toggle(
        &mut self,
        key: &str,
        value: bool,
        intents: &mut Vec<NativeWorkbenchIntent>,
    ) -> bool {
        match key {
            "terrain.asset.overwrite" => {
                if self.terrain_panel.set_overwrite(value) {
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                true
            }
            "terrain.brush.dry-run" => {
                if self.terrain_panel.set_dry_run(value) {
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                true
            }
            "terrain.brush.symmetry_x" => {
                let symmetry = if value {
                    raf_core::terrain::TerrainBrushSymmetry::X
                } else {
                    raf_core::terrain::TerrainBrushSymmetry::None
                };
                if self.terrain_workspace.brush_mut().set_symmetry(symmetry) {
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                true
            }
            "terrain.brush.symmetry_z" => {
                let symmetry = if value {
                    raf_core::terrain::TerrainBrushSymmetry::Z
                } else {
                    raf_core::terrain::TerrainBrushSymmetry::None
                };
                if self.terrain_workspace.brush_mut().set_symmetry(symmetry) {
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                true
            }
            "terrain.brush.snap" => {
                if self.terrain_workspace.brush_mut().set_grid_snap(value) {
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                true
            }
            key if key.starts_with("terrain.debug.") => {
                intents.push(NativeWorkbenchIntent::Terrain(
                    crate::terrain_panel::TerrainPanelAction::SetDebug {
                        key: key.to_string(),
                        value,
                    },
                ));
                true
            }
            _ => false,
        }
    }

    pub(super) fn handle_terrain_panel_text(&mut self, key: &str, value: &str) -> bool {
        match key {
            "terrain.asset.path" => {
                self.terrain_panel.set_reference(value.to_string());
                true
            }
            "terrain.asset.seed" => {
                if let Ok(seed) = value.trim().parse::<u64>() {
                    self.terrain_panel.set_seed(seed);
                }
                true
            }
            "terrain.asset.lod" => {
                if let Ok(lod) = value.trim().parse::<f32>() {
                    self.terrain_panel.set_lod_bias(lod);
                }
                true
            }
            "terrain.asset.view_distance" => {
                if let Ok(distance) = value.trim().parse::<f32>() {
                    self.terrain_panel.set_view_distance_m(distance);
                }
                true
            }
            "terrain.asset.size" => {
                if let Ok(value) = value.trim().parse::<f32>() {
                    self.terrain_panel.set_size_m(value);
                }
                true
            }
            "terrain.asset.chunk_size" => {
                if let Ok(value) = value.trim().parse::<f32>() {
                    self.terrain_panel.set_chunk_size_m(value);
                }
                true
            }
            "terrain.asset.resolution" => {
                if let Ok(value) = value.trim().parse::<f32>() {
                    self.terrain_panel.set_resolution_m(value);
                }
                true
            }
            "terrain.asset.height_scale" => {
                if let Ok(value) = value.trim().parse::<f32>() {
                    self.terrain_panel.set_height_scale_m(value);
                }
                true
            }
            "terrain.asset.base_height" => {
                if let Ok(value) = value.trim().parse::<f32>() {
                    self.terrain_panel.set_base_height_m(value);
                }
                true
            }
            "terrain.brush.x" => {
                self.terrain_panel.set_brush_x(parse_optional_f32(value));
                true
            }
            "terrain.brush.z" => {
                self.terrain_panel.set_brush_z(parse_optional_f32(value));
                true
            }
            "terrain.brush.radius" => {
                if let Ok(value) = value.trim().parse::<f32>() {
                    self.terrain_panel.set_radius_m(value);
                }
                true
            }
            "terrain.brush.strength" => {
                if let Ok(value) = value.trim().parse::<f32>() {
                    self.terrain_panel.set_strength(value);
                }
                true
            }
            "terrain.brush.target" => {
                self.terrain_panel
                    .set_target_height_m(parse_optional_f32(value));
                true
            }
            "terrain.road.json" => {
                self.terrain_panel.set_road_json(value.to_string());
                true
            }
            "terrain.brush.size" => {
                if let Ok(size) = value.trim().parse::<f32>() {
                    if self.terrain_workspace.brush_mut().set_size_m(size) {
                        self.terrain_panel.set_radius_m(size * 0.5);
                        self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                    }
                }
                true
            }
            "terrain.brush.spacing" => {
                if let Ok(spacing) = value.trim().parse::<f32>() {
                    if self.terrain_workspace.brush_mut().set_spacing_m(spacing) {
                        self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                    }
                }
                true
            }
            "terrain.brush.amplitude" => {
                if let Ok(amplitude) = value.trim().parse::<f32>() {
                    if self
                        .terrain_workspace
                        .sculpt_settings_mut()
                        .set_noise_amplitude_m(amplitude)
                    {
                        self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                    }
                }
                true
            }
            "terrain.brush.frequency" => {
                if let Ok(frequency) = value.trim().parse::<f32>() {
                    if self
                        .terrain_workspace
                        .sculpt_settings_mut()
                        .set_noise_frequency(frequency)
                    {
                        self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                    }
                }
                true
            }
            "terrain.brush.noise_seed" => {
                if let Ok(seed) = value.trim().parse::<u64>() {
                    if self
                        .terrain_workspace
                        .sculpt_settings_mut()
                        .set_noise_seed(seed)
                    {
                        self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                    }
                }
                true
            }
            "terrain.brush.terrace_step" => {
                if let Ok(step) = value.trim().parse::<f32>() {
                    if self
                        .terrain_workspace
                        .sculpt_settings_mut()
                        .set_terrace_step_m(step)
                    {
                        self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                    }
                }
                true
            }
            key if key.starts_with("terrain.region.") && key.ends_with("_x")
                || key.starts_with("terrain.region.") && key.ends_with("_z") =>
            {
                let Some(parsed) = parse_optional_f32(value) else {
                    return true;
                };
                let mut bounds = self.terrain_panel.region_bounds();
                match key {
                    "terrain.region.min_x" => bounds.min_x = parsed,
                    "terrain.region.min_z" => bounds.min_z = parsed,
                    "terrain.region.max_x" => bounds.max_x = parsed,
                    "terrain.region.max_z" => bounds.max_z = parsed,
                    _ => {}
                }
                if self.terrain_panel.set_region_bounds(bounds) {
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                true
            }
            _ => false,
        }
    }

    fn terrain_reference(&mut self) -> String {
        let typed = self
            .host
            .session()
            .interaction
            .controls
            .text("terrain.asset.path")
            .trim()
            .to_string();
        let reference = if typed.is_empty() {
            self.terrain_panel.reference().trim().to_string()
        } else {
            typed
        };
        self.terrain_panel.set_reference(reference.clone());
        reference
    }

    /// Builds the full `terrain.sculpt` request from the workspace brush and
    /// the mode-specific controls. The height modes send meters; the other
    /// modes send the normalized strength the domain brush validates.
    pub(crate) fn sculpt_request(&self) -> TerrainSculptRequest {
        let tool = self.terrain_workspace.tool();
        let mode = sculpt_mode_for(tool);
        let brush = self.terrain_workspace.brush();
        let sculpt = self.terrain_workspace.sculpt_settings();
        let typed_strength = self
            .control_f32("terrain.brush.strength")
            .unwrap_or(brush.strength())
            .clamp(0.0, 1.0);
        let strength = match mode {
            TerrainBrushMode::Raise | TerrainBrushMode::Lower => brush.sculpt_meters(),
            _ => typed_strength,
        };
        TerrainSculptRequest {
            mode,
            x: self.control_f32("terrain.brush.x"),
            z: self.control_f32("terrain.brush.z"),
            radius: self
                .control_f32("terrain.brush.radius")
                .unwrap_or(brush.radius_m()),
            strength,
            target_height: self.control_f32("terrain.brush.target"),
            lod: self.terrain_panel.lod(),
            dry_run: self.terrain_panel.dry_run(),
            falloff: brush.falloff().clone(),
            symmetry: brush.symmetry(),
            spacing_m: brush.spacing_m(),
            grid_snap_m: brush.grid_snap_m(),
            noise_amplitude_m: sculpt.noise_amplitude_m(),
            noise_frequency: sculpt.noise_frequency(),
            noise_seed: sculpt.noise_seed(),
            terrace_step_m: sculpt.terrace_step_m(),
            preset: self.terrain_workspace.stamp_preset().map(str::to_string),
        }
    }

    /// Relief preset armed for the next stamp, when any.
    pub(crate) fn terrain_stamp_preset(&self) -> Option<&str> {
        self.terrain_workspace.stamp_preset()
    }

    /// Builds a region request from the panel bounds and the captured
    /// polyline. Rectangle operations ignore the polyline entirely.
    pub(crate) fn region_action(
        &self,
        operation: crate::terrain_region::TerrainRegionOperation,
    ) -> crate::terrain_panel::TerrainPanelAction {
        use crate::terrain_region::TerrainRegionOperation;
        let draft = self.terrain_workspace.region();
        let points = (operation == TerrainRegionOperation::Split && draft.is_capture_shape())
            .then(|| draft.points_xz());
        let lasso = draft.shape() == TerrainRegionShapeKind::Lasso;
        let bounds = self.terrain_panel.region_bounds();
        let region = self.terrain_panel.region_selection().map(str::to_string);
        let target = self
            .terrain_panel
            .runtime()
            .regions
            .iter()
            .find(|entry| entry.is_default)
            .map(|entry| entry.id.clone())
            .filter(|id| Some(id.as_str()) != region.as_deref());
        crate::terrain_panel::TerrainPanelAction::Region {
            operation,
            bounds,
            points,
            lasso,
            region,
            target,
            name: "Terrain Region".to_string(),
        }
    }

    /// Region the paint/region actions act on. An explicit selection wins; a
    /// single-region terrain is unambiguous without one.
    fn active_region(&self) -> Option<String> {
        self.terrain_panel
            .region_selection()
            .map(str::to_string)
            .or_else(|| {
                let regions = &self.terrain_panel.runtime().regions;
                (regions.len() == 1).then(|| regions[0].id.clone())
            })
    }

    fn control_f32(&self, key: &str) -> Option<f32> {
        parse_optional_f32(self.host.session().interaction.controls.text(key))
    }

    fn control_u64(&self, key: &str) -> Option<u64> {
        self.host
            .session()
            .interaction
            .controls
            .text(key)
            .trim()
            .parse::<u64>()
            .ok()
    }
}

fn parse_optional_f32(value: &str) -> Option<f32> {
    let value = value.trim();
    if value.is_empty() {
        None
    } else {
        value.parse::<f32>().ok().filter(|value| value.is_finite())
    }
}

impl NativeGameWorkbench {
    /// Handles the commands owned by the Terrain workspace: the tool shelf, the
    /// brush bar, the paint stack and the region draft.
    pub(super) fn handle_terrain_workspace_command(
        &mut self,
        name: &str,
        intents: &mut Vec<NativeWorkbenchIntent>,
    ) -> bool {
        if let Some(slug) = name.strip_prefix("terrain.tool.") {
            if let Some(tool) = TerrainTool::from_slug(slug) {
                // An explicit tool choice leaves stamp mode. The relief card
                // re-arms it with the preset the author picked.
                self.clear_terrain_stamp();
                if tool == TerrainTool::Select {
                    if self.terrain_workspace.exit_sculpt() {
                        self.terrain_motion.set_target(0.0);
                        self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                    }
                    return true;
                }
                if self.terrain_workspace.set_tool(tool) {
                    self.terrain_workspace.enter_sculpt();
                    self.terrain_panel.set_section(workspace_section_for(tool));
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                return true;
            }
        }
        if let Some(slug) = name.strip_prefix("terrain.brush.falloff.") {
            if let Some(falloff) = falloff_from_slug(slug) {
                if self.terrain_workspace.brush_mut().set_falloff(falloff) {
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
            }
            return true;
        }
        if let Some(slug) = name.strip_prefix("terrain.brush.preset.") {
            if let Some(preset) = BrushPreset::from_slug(slug) {
                if self.terrain_workspace.brush_mut().apply_preset(preset) {
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
            }
            return true;
        }
        if let Some(slug) = name.strip_prefix("terrain.panel.preset.") {
            if crate::terrain_workspace::preset_by_id(slug).is_some() {
                // A preset card arms one relief stamp: the next click applies
                // `terrain.sculpt preset=<id>` at the hit, with one undo entry.
                self.terrain_workspace
                    .set_selected_preset(Some(slug.to_string()));
                self.terrain_panel
                    .set_selected_preset(Some(slug.to_string()));
                self.terrain_workspace.set_tool(TerrainTool::Raise);
                self.terrain_workspace.enter_sculpt();
                if self.terrain_panel.reference().trim().is_empty() {
                    if let Some(root) = self.terrain_root.as_ref() {
                        self.terrain_panel.set_reference(root.asset.clone());
                    }
                }
                self.terrain_panel.set_section(TerrainPanelSection::Sculpt);
                self.terrain_motion.set_target(1.0);
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            }
            return true;
        }
        if let Some(slug) = name.strip_prefix("terrain.panel.region.shape.") {
            if let Some(shape) = TerrainRegionShapeKind::from_slug(slug) {
                self.terrain_workspace.region_mut().set_shape(shape);
                self.terrain_panel.set_region_shape(shape);
                if shape != TerrainRegionShapeKind::Rectangle {
                    self.terrain_workspace.set_tool(TerrainTool::Region);
                    self.terrain_workspace.enter_sculpt();
                    self.terrain_panel.set_section(TerrainPanelSection::Region);
                }
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            }
            return true;
        }
        if let Some(index) = name
            .strip_prefix("terrain.panel.layer.visible.")
            .and_then(|index| index.parse::<usize>().ok())
        {
            if self.terrain_panel.set_layer_visible(index, true) {
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            }
            return true;
        }
        if let Some(index) = name
            .strip_prefix("terrain.panel.layer.lock.")
            .and_then(|index| index.parse::<usize>().ok())
        {
            if self.terrain_panel.set_layer_locked(index, true) {
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            }
            return true;
        }
        if let Some(region) = name
            .strip_prefix("terrain.panel.region.select.")
            .map(str::to_string)
        {
            if self.terrain_panel.set_region_selection(Some(region)) {
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            }
            return true;
        }
        if let Some(operation) = region_operation_for(name) {
            let action = self.region_action(operation);
            intents.push(NativeWorkbenchIntent::Terrain(action));
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            return true;
        }
        match name {
            "terrain.panel.region.points.apply" => {
                let action =
                    self.region_action(crate::terrain_region::TerrainRegionOperation::Split);
                intents.push(NativeWorkbenchIntent::Terrain(action));
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            "terrain.panel.region.points.cancel" => {
                if self.terrain_workspace.region_mut().clear_points() {
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                true
            }
            "terrain.panel.measure.clear" => {
                if self.terrain_workspace.measure_mut().clear() {
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                true
            }
            "terrain.paint.weight" => {
                if self.terrain_panel.set_paint_eraser(false) {
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                true
            }
            "terrain.paint.eraser" => {
                if self.terrain_panel.set_paint_eraser(true) {
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                true
            }
            "terrain.sculpt.exit" => {
                self.clear_terrain_stamp();
                if self.terrain_workspace.exit_sculpt() {
                    self.terrain_motion.set_target(0.0);
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                true
            }
            "terrain.stamp.cancel" => {
                self.clear_terrain_stamp();
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            "terrain.brush.undo" | "terrain.brush.redo" => {
                let reference = self.terrain_reference();
                intents.push(NativeWorkbenchIntent::Terrain(
                    crate::terrain_panel::TerrainPanelAction::Undo {
                        reference,
                        forward: name == "terrain.brush.redo",
                    },
                ));
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            "terrain.sculpt.toggle" => {
                if let Some(reference) = self.toggle_terrain_sculpt() {
                    intents.push(NativeWorkbenchIntent::Terrain(
                        crate::terrain_panel::TerrainPanelAction::Refresh { reference },
                    ));
                }
                true
            }
            _ => false,
        }
    }

    /// Drops the armed relief stamp and keeps the current brush tool.
    pub(crate) fn clear_terrain_stamp(&mut self) {
        if self.terrain_workspace.clear_selected_preset() {
            self.terrain_panel.set_selected_preset(None);
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
        }
    }

    /// Enters or leaves the Terrain sculpt session.
    ///
    /// Returns the active terrain reference when sculpt was entered so the
    /// caller can refresh the runtime summary used by the base-plane brush
    /// fallback.
    pub(crate) fn toggle_terrain_sculpt(&mut self) -> Option<String> {
        let sculpting = self.terrain_workspace.sculpt_active();
        if sculpting {
            self.terrain_workspace.exit_sculpt();
            self.terrain_motion.set_target(0.0);
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            return None;
        }
        self.terrain_workspace.enter_sculpt();
        self.world_system = WorldSystem::Terrain;
        self.hierarchy_active_tab = "world".into();
        // Entering sculpt must immediately reveal the terrain instrument,
        // even when the user pressed Ctrl+T from the hierarchy without a
        // selected region. Resolve the root asset as the active terrain.
        self.terrain_panel.set_section(TerrainPanelSection::Sculpt);
        if self.terrain_panel.reference().trim().is_empty() {
            if let Some(root) = self.terrain_root.as_ref() {
                self.terrain_panel.set_reference(root.asset.clone());
            }
        }
        let reference = self.terrain_panel.reference().trim().to_string();
        self.terrain_motion.set_target(1.0);
        self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
        (!reference.is_empty()).then_some(reference)
    }
}

/// Resolves the region operation requested by a Region section command.
fn region_operation_for(name: &str) -> Option<crate::terrain_region::TerrainRegionOperation> {
    use crate::terrain_region::TerrainRegionOperation;
    match name {
        "terrain.panel.region.apply" => Some(TerrainRegionOperation::Create),
        "terrain.panel.region.split" => Some(TerrainRegionOperation::Split),
        "terrain.panel.region.merge" => Some(TerrainRegionOperation::Merge),
        "terrain.panel.region.resize" => Some(TerrainRegionOperation::Resize),
        "terrain.panel.region.move" => Some(TerrainRegionOperation::Move),
        _ => None,
    }
}

/// Maps a legacy sculpt mode slug onto the workspace tool that owns it.
fn tool_for_sculpt_mode(slug: &str) -> Option<TerrainTool> {
    match slug {
        "raise" => Some(TerrainTool::Raise),
        "lower" => Some(TerrainTool::Lower),
        "smooth" => Some(TerrainTool::Smooth),
        "flatten" => Some(TerrainTool::Flatten),
        "noise" => Some(TerrainTool::Noise),
        "erode" | "erosion" => Some(TerrainTool::Erosion),
        "terrace" => Some(TerrainTool::Terrace),
        "paint_layer" | "paint" => Some(TerrainTool::PaintLayer),
        _ => None,
    }
}

/// Resolves the backend sculpt mode of the active tool.
fn sculpt_mode_for(tool: TerrainTool) -> TerrainBrushMode {
    match tool {
        TerrainTool::Lower => TerrainBrushMode::Lower,
        TerrainTool::Smooth => TerrainBrushMode::Smooth,
        TerrainTool::Flatten => TerrainBrushMode::Flatten,
        TerrainTool::Noise => TerrainBrushMode::Noise,
        TerrainTool::Erosion => TerrainBrushMode::Erode,
        TerrainTool::Terrace => TerrainBrushMode::Terrace,
        TerrainTool::PaintLayer => TerrainBrushMode::PaintLayer,
        TerrainTool::Select
        | TerrainTool::Region
        | TerrainTool::Delete
        | TerrainTool::Measure
        | TerrainTool::Raise => TerrainBrushMode::Raise,
    }
}

/// Maps a tool onto the panel section that shows its controls.
fn workspace_section_for(tool: TerrainTool) -> TerrainPanelSection {
    match tool {
        TerrainTool::PaintLayer => TerrainPanelSection::Paint,
        TerrainTool::Region => TerrainPanelSection::Region,
        _ => TerrainPanelSection::Sculpt,
    }
}

/// Resolves one falloff slug into the domain falloff.
fn falloff_from_slug(slug: &str) -> Option<TerrainBrushFalloff> {
    match slug {
        "linear" => Some(TerrainBrushFalloff::Linear),
        "smooth" => Some(TerrainBrushFalloff::Smooth),
        "sharp" => Some(TerrainBrushFalloff::Sharp),
        _ => None,
    }
}
