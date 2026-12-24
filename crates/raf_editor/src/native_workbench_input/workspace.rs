//! Game Hierarchy navigation, World systems, Project Settings tab commands and
//! Game-only modal/contextual particle commands.
//!
//! Everything here is transient editor presentation state. Scene and project
//! mutations still travel through the existing command and history paths, and
//! Electronics never consumes these commands.

use super::*;
use crate::editor_workspace::{ProjectSettingsCategory, WorldSystem};

impl NativeGameWorkbench {
    pub(crate) fn select_world_system(&mut self, system: WorldSystem) {
        if self.project_type != ProjectType::Game {
            return;
        }
        let changed = self.world_system != system || self.hierarchy_active_tab != "world";
        self.interface_scene_view();
        self.hierarchy_active_tab = "world".into();
        self.world_system = system;
        self.inspector_add_component_open = false;
        if changed && system.uses_lighting_panel() {
            self.lighting_section = if system == WorldSystem::Lighting {
                "sun".into()
            } else {
                "overview".into()
            };
        }
        self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
    }

    pub(crate) fn open_project_settings_tab(&mut self) {
        if self.project_type != ProjectType::Game {
            return;
        }
        self.interface_scene_view();
        self.hierarchy_active_tab = "project-settings".into();
        self.inspector_add_component_open = false;
        self.assets_surface.close_menus();
        self.assets_surface.close_modals();
        self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
    }

    pub(super) fn open_particle_asset(&mut self, row: &str) {
        self.assets_surface.close_menus();
        self.assets_surface.close_modals();
        self.assets_surface.selected_asset = Some(row.to_string());
        self.open_particle_editor_asset(row);
    }

    fn show_inspector_for_particle_editor(&self, intents: &mut Vec<NativeWorkbenchIntent>) {
        if self
            .last_layout
            .is_some_and(|layout| layout.right_panel.is_none())
        {
            intents.push(NativeWorkbenchIntent::Command(
                crate::application_menu::command::VIEW_INSPECTOR.to_string(),
            ));
        }
    }

    pub(super) fn handle_workspace_command(
        &mut self,
        name: &String,
        scene: &SceneGraph,
        selected: &[SceneNodeId],
        intents: &mut Vec<NativeWorkbenchIntent>,
    ) -> bool {
        if self.project_type != ProjectType::Game {
            return false;
        }
        if let Some(action) = name.strip_prefix("starter.") {
            self.starter_action(action, intents);
            return true;
        }
        if let Some(slug) = name.strip_prefix("workspace.world-system:") {
            if let Some(system) = WorldSystem::from_slug(slug) {
                self.select_world_system(system);
                if let Some(layout) = self.last_layout {
                    if layout.left_panel.is_none() {
                        intents.push(NativeWorkbenchIntent::Command(
                            crate::application_menu::command::VIEW_HIERARCHY.to_string(),
                        ));
                    }
                    if layout.right_panel.is_none() {
                        intents.push(NativeWorkbenchIntent::Command(
                            crate::application_menu::command::VIEW_INSPECTOR.to_string(),
                        ));
                    }
                }
            }
            return true;
        }
        if name == "inspector.add-component.open" {
            self.inspector_add_component_open = true;
            self.inspector_particle_query.clear();
            self.assets_surface.close_menus();
            self.assets_surface.close_modals();
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            return true;
        }
        if name == "inspector.add-component.close" {
            if self.inspector_add_component_open {
                self.inspector_add_component_open = false;
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            }
            return true;
        }
        if name == "inspector.add-component.camera" {
            if let Some(id) = selected.first().copied().filter(|id| scene.get(*id).is_some()) {
                if let Some(node) = scene.get(id) {
                    intents.push(NativeWorkbenchIntent::Command(format!(
                        "console.submit:/game.camera action=add target={}",
                        node.uuid
                    )));
                }
            }
            self.inspector_add_component_open = false;
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            return true;
        }
        if let Some(row) = name.strip_prefix("inspector.add-component.particle:") {
            if let Some(id) = selected.first().copied().filter(|id| scene.get(*id).is_some()) {
                intents.push(NativeWorkbenchIntent::Command(format!(
                    "inspector.attach-particle:{}:{}",
                    id.0, row
                )));
            }
            self.inspector_add_component_open = false;
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            return true;
        }
        if let Some(row) = name.strip_prefix("inspector.add-component.particle-asset:") {
            if let Some(id) = selected.first().copied().filter(|id| scene.get(*id).is_some()) {
                intents.push(NativeWorkbenchIntent::Command(format!(
                    "inspector.attach-particle:{}:{}",
                    id.0, row
                )));
            }
            self.inspector_add_component_open = false;
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            return true;
        }
        if let Some(slug) = name.strip_prefix("inspector.add-component.particle-template:") {
            if let Some(id) = selected.first().copied().filter(|id| scene.get(*id).is_some()) {
                if let Some(row) = self.ensure_particle_template_row(slug) {
                    intents.push(NativeWorkbenchIntent::Command(format!(
                        "inspector.attach-particle:{}:{}",
                        id.0, row
                    )));
                }
            }
            self.inspector_add_component_open = false;
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            return true;
        }
        if name == "inspector.add-component.proximity" {
            if let Some(n) = selected.first().and_then(|id| scene.get(*id)) {
                intents.push(NativeWorkbenchIntent::Command(format!(
                    "console.submit:/game.generate_prefab kind=interactable target={}",
                    n.uuid
                )));
            }
            self.inspector_add_component_open = false;
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            return true;
        }
        if name == "inspector.add-component.particle-create" {
            if let Some(id) = selected
                .first()
                .copied()
                .filter(|id| scene.get(*id).is_some())
            {
                if let Some(row) = self.ensure_particle_template_row("blank") {
                    intents.push(NativeWorkbenchIntent::Command(format!(
                        "inspector.attach-particle:{}:{}",
                        id.0, row
                    )));
                }
            }
            self.inspector_add_component_open = false;
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            return true;
        }
        if let Some(row) = name.strip_prefix("inspector.add-component.billboard:") {
            if let Some(id) = selected.first().copied().filter(|id| scene.get(*id).is_some()) {
                intents.push(NativeWorkbenchIntent::Command(format!(
                    "inspector.attach-billboard:{}:{}",
                    id.0, row
                )));
            }
            self.inspector_add_component_open = false;
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            return true;
        }
        if let Some(row) = name.strip_prefix("inspector.add-component.audio:") {
            if let Some(id) = selected.first().copied().filter(|id| scene.get(*id).is_some()) {
                if let Some(node) = scene.get(id) {
                    intents.push(NativeWorkbenchIntent::Command(format!(
                        "console.submit:/game.audio action=attach target={} clip={row}",
                        node.uuid
                    )));
                }
            }
            self.inspector_add_component_open = false;
            self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            return true;
        }
        if name == "particle_editor.close" {
            if self.particle_editor.take().is_some() {
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            }
            return true;
        }
        if name == "particle_editor.place" {
            let Some(row) = self
                .particle_editor
                .as_ref()
                .map(|host| host.asset_path().to_string())
            else {
                return true;
            };
            let stem = std::path::Path::new(&row)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("Particles")
                .to_string();
            intents.push(NativeWorkbenchIntent::Command(format!(
                "console.submit:/particles.attach {}",
                serde_json::json!({"asset": row, "name": stem})
            )));
            return true;
        }
        if let Some(raw_id) = name.strip_prefix("particle_editor.open-for-entity:") {
            if let Ok(raw_id) = raw_id.parse::<usize>() {
                if let Some(row) = scene
                    .get(SceneNodeId(raw_id))
                    .and_then(|node| node.particle_system.as_ref())
                    .map(|component| component.asset.clone())
                {
                    if !row.trim().is_empty() && self.open_particle_editor_asset(&row) {
                        self.show_inspector_for_particle_editor(intents);
                    }
                }
            }
            return true;
        }
        if let Some(row) = name.strip_prefix("particle_editor.open-asset:") {
            if self.open_particle_editor_asset(row) {
                self.show_inspector_for_particle_editor(intents);
            }
            return true;
        }
        if let Some(slug) = name.strip_prefix("project-settings.category:") {
            if let Some(category) = ProjectSettingsCategory::from_slug(slug) {
                self.project_settings_category = category;
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            }
            return true;
        }
        if name == "project-settings.open" || name == "project-settings.modal.open" {
            self.open_project_settings_tab();
            return true;
        }
        false
    }
}
