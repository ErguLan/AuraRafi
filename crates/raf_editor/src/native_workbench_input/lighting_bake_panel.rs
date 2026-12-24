use super::*;

use crate::commands::lighting_bake::LightingBakeQuality;

impl NativeGameWorkbench {
    pub(super) fn handle_lighting_bake_panel_command(
        &mut self,
        name: &str,
        intents: &mut Vec<NativeWorkbenchIntent>,
    ) -> bool {
        if let Some(slug) = name.strip_prefix("lighting.bake.panel.quality.") {
            if let Some(quality) = LightingBakeQuality::from_slug(slug) {
                if self.lighting_bake_panel.set_quality(quality) {
                    self.seed_lighting_bake_controls();
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                return true;
            }
        }
        match name {
            "lighting.bake.panel.run" => {
                let reference = self.lighting_reference();
                let scene = self.lighting_scene();
                self.lighting_bake_panel.set_reference(reference.clone());
                self.lighting_bake_panel.set_scene(scene.clone());
                intents.push(NativeWorkbenchIntent::LightingBake(
                    crate::lighting_bake_panel::LightingBakePanelAction::Bake {
                        reference,
                        scene,
                        quality: self.lighting_bake_panel.quality(),
                        rays: self
                            .control_u32("lighting.bake.rays")
                            .unwrap_or(self.lighting_bake_panel.rays()),
                        page_size: self
                            .control_u32("lighting.bake.page_size")
                            .unwrap_or(self.lighting_bake_panel.page_size()),
                        dry_run: self.lighting_bake_panel.dry_run(),
                        hardware_rays: self.lighting_bake_panel.hardware_rays,
                        overwrite: self.lighting_bake_panel.overwrite(),
                    },
                ));
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            "lighting.bake.panel.cancel" => {
                intents.push(NativeWorkbenchIntent::LightingBake(
                    crate::lighting_bake_panel::LightingBakePanelAction::Cancel,
                ));
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            "lighting.bake.panel.refresh" => {
                intents.push(NativeWorkbenchIntent::LightingBake(
                    crate::lighting_bake_panel::LightingBakePanelAction::Refresh,
                ));
                true
            }
            _ => false,
        }
    }

    pub(super) fn handle_lighting_bake_panel_toggle(&mut self, key: &str, value: bool) -> bool {
        match key {
            "lighting.bake.hardware-rays" => {
                self.lighting_bake_panel.hardware_rays = value;
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            "lighting.bake.dry-run" => {
                if self.lighting_bake_panel.set_dry_run(value) {
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                true
            }
            "lighting.bake.overwrite" => {
                if self.lighting_bake_panel.set_overwrite(value) {
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                true
            }
            _ => false,
        }
    }

    pub(super) fn handle_lighting_bake_panel_text(&mut self, key: &str, value: &str) -> bool {
        match key {
            "lighting.bake.path" => {
                self.lighting_bake_panel.set_reference(value.to_string());
                true
            }
            "lighting.bake.scene" => {
                self.lighting_bake_panel.set_scene(value.to_string());
                true
            }
            "lighting.bake.rays" => {
                if let Ok(rays) = value.trim().parse::<u32>() {
                    self.lighting_bake_panel.set_rays(rays);
                }
                true
            }
            "lighting.bake.page_size" => {
                if let Ok(page_size) = value.trim().parse::<u32>() {
                    self.lighting_bake_panel.set_page_size(page_size);
                }
                true
            }
            _ => false,
        }
    }

    fn lighting_reference(&mut self) -> String {
        let typed = self
            .host
            .session()
            .interaction
            .controls
            .text("lighting.bake.path")
            .trim()
            .to_string();
        let reference = if typed.is_empty() {
            self.lighting_bake_panel.reference().trim().to_string()
        } else {
            typed
        };
        self.lighting_bake_panel.set_reference(reference.clone());
        reference
    }

    fn lighting_scene(&mut self) -> String {
        let typed = self
            .host
            .session()
            .interaction
            .controls
            .text("lighting.bake.scene")
            .trim()
            .to_string();
        let scene = if typed.is_empty() {
            self.lighting_bake_panel.scene().trim().to_string()
        } else {
            typed
        };
        self.lighting_bake_panel.set_scene(scene.clone());
        scene
    }

    fn control_u32(&self, key: &str) -> Option<u32> {
        self.host
            .session()
            .interaction
            .controls
            .text(key)
            .trim()
            .parse::<u32>()
            .ok()
    }

    fn seed_lighting_bake_controls(&mut self) {
        self.host.session_mut().interaction.controls.set_text(
            "lighting.bake.rays",
            self.lighting_bake_panel.rays().to_string(),
            12,
        );
        self.host.session_mut().interaction.controls.set_text(
            "lighting.bake.page_size",
            self.lighting_bake_panel.page_size().to_string(),
            12,
        );
    }
}
