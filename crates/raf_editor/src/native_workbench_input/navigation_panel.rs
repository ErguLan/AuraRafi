use super::*;

use crate::navigation_panel::{NavigationDebugLayer, NavigationPanelAction};
use crate::panels::navigation_surface::NavigationPanelSection;

impl NativeGameWorkbench {
    /// Panel-local tabs and action buttons. Every action that needs the runtime
    /// becomes a typed intent; this method never touches navigation state.
    pub(super) fn handle_navigation_panel_command(
        &mut self,
        name: &str,
        intents: &mut Vec<NativeWorkbenchIntent>,
    ) -> bool {
        if let Some(slug) = name.strip_prefix("navigation.panel.section.") {
            let section = match slug {
                "bake" => Some(NavigationPanelSection::Bake),
                "debug" => Some(NavigationPanelSection::Debug),
                "traffic" => Some(NavigationPanelSection::Traffic),
                _ => None,
            };
            if let Some(section) = section {
                if self.navigation_panel.set_section(section) {
                    self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                }
                return true;
            }
        }
        match name {
            "navigation.panel.bake" => {
                self.emit_navigation_bake(intents, false);
                true
            }
            "navigation.panel.rebuild" => {
                self.emit_navigation_bake(intents, true);
                true
            }
            "navigation.panel.load" => {
                let reference = self.navigation_reference();
                self.navigation_panel.begin_job_reference(reference.clone());
                intents.push(NativeWorkbenchIntent::Navigation(
                    NavigationPanelAction::Load { reference },
                ));
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            "navigation.panel.cancel" => {
                intents.push(NativeWorkbenchIntent::Navigation(
                    NavigationPanelAction::Cancel,
                ));
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            "navigation.panel.traffic.apply" => {
                let json = self
                    .host
                    .session()
                    .interaction
                    .controls
                    .text("navigation.traffic.json")
                    .to_string();
                self.navigation_panel.set_traffic_json(json.clone());
                intents.push(NativeWorkbenchIntent::Navigation(
                    NavigationPanelAction::ApplyTraffic { json },
                ));
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            "navigation.panel.traffic.save" => {
                intents.push(NativeWorkbenchIntent::Navigation(
                    NavigationPanelAction::SaveTraffic {
                        reference: self.navigation_reference(),
                    },
                ));
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                true
            }
            _ => false,
        }
    }

    fn emit_navigation_bake(
        &mut self,
        intents: &mut Vec<NativeWorkbenchIntent>,
        rebuild: bool,
    ) {
        if self.navigation_panel.runtime().status
            == crate::navigation_job::NavigationJobStatus::Running
        {
            return;
        }
        let reference = self.navigation_reference();
        let dry_run = self.navigation_panel.dry_run();
        self.navigation_panel
            .begin_job_reference(reference.clone());
        intents.push(NativeWorkbenchIntent::Navigation(if rebuild {
            NavigationPanelAction::Rebuild {
                reference,
                dry_run,
            }
        } else {
            NavigationPanelAction::Bake {
                reference,
                dry_run,
            }
        }));
        self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
    }

    fn navigation_reference(&mut self) -> String {
        let typed = self
            .host
            .session()
            .interaction
            .controls
            .text("navigation.bake.path")
            .trim()
            .to_string();
        let reference = if typed.is_empty() {
            self.navigation_panel.reference().trim().to_string()
        } else {
            typed
        };
        self.navigation_panel.set_reference(reference.clone());
        reference
    }

    pub(super) fn handle_navigation_panel_toggle(
        &mut self,
        key: &str,
        value: bool,
        intents: &mut Vec<NativeWorkbenchIntent>,
    ) -> bool {
        if key == "navigation.bake.dry-run" {
            if self.navigation_panel.set_dry_run(value) {
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
            }
            return true;
        }
        if let Some(slug) = key.strip_prefix("navigation.debug.") {
            if let Some(layer) = NavigationDebugLayer::from_slug(slug) {
                intents.push(NativeWorkbenchIntent::Navigation(
                    NavigationPanelAction::SetDebug { layer, value },
                ));
                self.toolbar_revision = self.toolbar_revision.wrapping_add(1).max(1);
                return true;
            }
        }
        false
    }
}
