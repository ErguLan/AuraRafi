//! Hosts the Game viewport as the Electronics PCB 3D editor.
//!
//! The projected scene is transient. Component moves and rotations write back
//! to `PcbLayout` through the Electronics history stack.

use glam::Vec3;
use raf_core::scene::{SceneGraph, SceneNodeId};
use raf_electronics::{apply_component_pose, pcb_fingerprint, project_pcb_scene, PcbSceneTarget};

use crate::electronics_controller::NativeElectronicsEditor;
use crate::electronics_history::ElectronicsDocumentSnapshot;

impl NativeElectronicsEditor {
    pub fn pcb_view_3d(&self) -> bool {
        self.pcb_preview_open
            && self.pcb_3d_allowed
            && self.active_surface == raf_electronics::CadSurfaceKind::Pcb
    }

    pub fn pcb_3d_allowed(&self) -> bool {
        self.pcb_3d_allowed
    }

    pub fn set_pcb_view_3d(&mut self, enabled: bool) -> Result<(), &'static str> {
        if enabled && !self.pcb_3d_allowed {
            self.pcb_preview_open = false;
            self.pcb_projected = None;
            return Err("electronics.pcb.view3d_disabled");
        }
        if enabled {
            self.set_surface(raf_electronics::CadSurfaceKind::Pcb);
            self.pcb_preview_open = true;
            let _ = self.ensure_pcb_projection();
        } else {
            self.pcb_preview_open = false;
            self.pcb_projected = None;
        }
        self.touch_ui();
        Ok(())
    }

    pub fn pcb_view3d_report(&mut self) -> serde_json::Value {
        let projected = raf_electronics::project_pcb_scene(&self.pcb);
        serde_json::json!({
            "ok": true,
            "view": if self.pcb_view_3d() { "3d" } else { "2d" },
            "enabled": self.pcb_3d_allowed,
            "nodes": projected.node_count(),
            "components": self.pcb.components.len(),
            "traces": self.pcb.traces.len(),
            "vias": self.pcb.vias.len(),
            "board_extent_m": projected.board_extent_m,
            "units": "meters",
            "source": "PcbLayout",
        })
    }

    pub fn pcb_scene(&self) -> Option<&SceneGraph> {
        self.pcb_projected
            .as_ref()
            .map(|projected| &projected.scene)
    }

    pub fn pcb_scene_mut(&mut self) -> Option<&mut SceneGraph> {
        self.pcb_projected
            .as_mut()
            .map(|projected| &mut projected.scene)
    }

    pub fn ensure_pcb_projection(&mut self) -> bool {
        if !self.pcb_view_3d() {
            return false;
        }
        let fingerprint = pcb_fingerprint(&self.pcb);
        if self.pcb_projected_fingerprint == fingerprint && self.pcb_projected.is_some() {
            return false;
        }
        self.pcb_projected = Some(project_pcb_scene(&self.pcb));
        self.pcb_projected_fingerprint = fingerprint;
        self.pcb_3d_framed = false;
        true
    }

    pub fn pcb_board_focus(&self) -> Option<(Vec3, f32)> {
        self.pcb_projected
            .as_ref()
            .map(|projected| (projected.board_center_m, projected.board_extent_m))
    }

    pub fn take_pcb_3d_frame_request(&mut self) -> Option<(Vec3, f32)> {
        if self.pcb_3d_framed {
            return None;
        }
        self.pcb_3d_framed = true;
        self.pcb_board_focus()
    }

    pub fn sync_pcb_3d_selection(&mut self, selected: &[SceneNodeId]) {
        let Some(projected) = self.pcb_projected.as_ref() else {
            return;
        };
        let Some(id) = selected.first().copied() else {
            return;
        };
        match projected.target_for_node(&projected.scene, id) {
            Some(PcbSceneTarget::Component(component_id)) => {
                let _ = self.select_component_by_id(component_id);
            }
            Some(PcbSceneTarget::Pad { component_id, .. }) => {
                let _ = self.select_component_by_id(component_id);
            }
            Some(PcbSceneTarget::Via(via_id)) => {
                let _ = self.select_component_by_id(via_id);
            }
            _ => {}
        }
    }

    /// Commits component poses after a viewport gizmo gesture.
    pub fn commit_pcb_scene_edits(&mut self) -> bool {
        let Some(projected) = self.pcb_projected.as_ref() else {
            return false;
        };
        let mut poses = Vec::new();
        for (id, node) in projected.scene.iter() {
            if let Some(PcbSceneTarget::Component(component_id)) =
                projected.target_for_node(&projected.scene, id)
            {
                poses.push((component_id, node.position, node.rotation.y));
            }
        }
        let before = self.snapshot();
        let mut changed = false;
        for (component_id, position, yaw) in poses {
            changed |= apply_component_pose(&mut self.pcb, component_id, position, yaw);
        }
        if !changed {
            return false;
        }
        self.history.record(
            before,
            &ElectronicsDocumentSnapshot {
                schematic: self.schematic.clone(),
                pcb: self.pcb.clone(),
            },
        );
        self.dirty = true;
        self.rebuild_scene();
        self.pcb_projected = Some(project_pcb_scene(&self.pcb));
        self.pcb_projected_fingerprint = pcb_fingerprint(&self.pcb);
        self.touch_ui();
        true
    }
}
