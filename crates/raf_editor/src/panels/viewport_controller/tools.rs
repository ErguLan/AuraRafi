use super::*;

impl NativeGameViewportController {
    pub(super) fn apply_tool_shortcuts(
        &mut self,
        input: ViewportInputFrame,
        scene: &mut SceneGraph,
    ) -> bool {
        if !input.keyboard_enabled || input.button_down(PointerButton::Primary) {
            return false;
        }
        if self.edit_mode == NativeViewportEditMode::Mesh {
            return self.apply_mesh_shortcuts(input, scene);
        }
        if input.modifiers.command_modifier() {
            return false;
        }
        if input.key_pressed(InputKey::G) {
            self.set_gizmo_mode(GizmoMode::Translate);
        } else if input.key_pressed(InputKey::R) {
            self.set_gizmo_mode(GizmoMode::Rotate);
        } else if input.key_pressed(InputKey::T) {
            self.set_gizmo_mode(GizmoMode::Scale);
        } else if input.key_pressed(InputKey::C) {
            self.bridge.gizmo_mut().visible = false;
        } else if input.key_pressed(InputKey::F) && self.focus_lock_enabled {
            self.focus_selection(scene);
        } else if input.key_pressed(InputKey::Tab) && !self.selected.is_empty() {
            return self.enter_mesh_edit(scene);
        }
        if input.key_pressed(InputKey::Numpad2) {
            self.mode = NativeViewportMode::View2d;
        } else if input.key_pressed(InputKey::Numpad3) {
            self.mode = NativeViewportMode::View3d;
        }
        false
    }

    pub(super) fn apply_mesh_shortcuts(
        &mut self,
        input: ViewportInputFrame,
        scene: &mut SceneGraph,
    ) -> bool {
        if input.key_pressed(InputKey::Tab) {
            return self.finish_mesh_edit(scene, true);
        }
        if input.key_pressed(InputKey::Escape) {
            return self.finish_mesh_edit(scene, false);
        }
        if input.key_pressed(InputKey::Digit1) {
            self.set_mesh_select_mode(MeshSelectMode::Vertex);
        } else if input.key_pressed(InputKey::Digit2) {
            self.set_mesh_select_mode(MeshSelectMode::Edge);
        } else if input.key_pressed(InputKey::Digit3) {
            self.set_mesh_select_mode(MeshSelectMode::Face);
        }
        if input.key_pressed(InputKey::G) && !input.modifiers.command_modifier() {
            self.mesh_axis = None;
            self.refresh_mesh_status(scene);
        }
        if input.modifiers.shift {
            if input.key_pressed(InputKey::X) {
                self.mesh_axis = Some(0);
            } else if input.key_pressed(InputKey::Y) {
                self.mesh_axis = Some(1);
            } else if input.key_pressed(InputKey::Z) {
                self.mesh_axis = Some(2);
            }
        }
        if input.key_pressed(InputKey::A) && !input.modifiers.command_modifier() {
            self.bridge.edit_session_mut().select_all(scene);
            self.refresh_mesh_status(scene);
        } else if input.key_pressed(InputKey::Backspace) {
            self.bridge.edit_session_mut().clear_selection();
            self.refresh_mesh_status(scene);
        }
        if input.key_pressed(InputKey::E) && !input.modifiers.command_modifier() {
            return self.mesh_extrude(scene);
        }
        if input.key_pressed(InputKey::I) && !input.modifiers.command_modifier() {
            return self.mesh_inset(scene);
        }
        if input.key_pressed(InputKey::R) && input.modifiers.command_modifier() {
            return self.mesh_subdivide(scene);
        }
        if input.key_pressed(InputKey::X) || input.key_pressed(InputKey::Delete) {
            return self.mesh_delete_faces(scene);
        }
        false
    }

    pub(super) fn set_mesh_select_mode(&mut self, mode: MeshSelectMode) {
        self.bridge.edit_session_mut().set_mode(mode);
        self.mesh_status = Some(format!("Select: {}", mode.slug()));
    }

    pub(super) fn refresh_mesh_status(&mut self, scene: &SceneGraph) {
        let session = self.bridge.edit_session();
        let vertices = session.selected_vertices.len();
        let faces = session.selected_faces.len();
        let total_vertices = session.mesh(scene).map_or(0, |mesh| mesh.vertices.len());
        let total_faces = session.mesh(scene).map_or(0, |mesh| mesh.face_count());
        let axis = match self.mesh_axis {
            Some(0) => " | axis X",
            Some(1) => " | axis Y",
            Some(2) => " | axis Z",
            _ => "",
        };
        self.mesh_status = Some(format!(
            "{}V selected | {}F selected | {}V / {}F total{}",
            vertices, faces, total_vertices, total_faces, axis
        ));
    }

    pub(super) fn enter_mesh_edit(&mut self, scene: &mut SceneGraph) -> bool {
        if self.selected.len() != 1 {
            self.edit_notice = true;
            return false;
        }
        let Some(id) = self.selected.first().copied() else {
            return false;
        };
        let Some(node) = scene.get(id) else {
            return false;
        };
        if node.is_folder {
            self.mesh_status = Some("Folders have no mesh topology to edit.".into());
            self.edit_notice = true;
            return false;
        }
        let primitive = node.primitive;
        let imported = node.mesh_asset.is_some() && node.editable_mesh.is_none();
        self.mesh_entry_snapshot = Some(scene.clone());
        let mut changed = false;
        if node.editable_mesh.is_none() {
            let data = if imported {
                let Some(root) = self.project_root.clone() else {
                    self.mesh_status =
                        Some("Open a project before editing an imported mesh.".into());
                    self.edit_notice = true;
                    return false;
                };
                let _guard = crate::commands::game::bind_project_root(Some(root));
                match crate::commands::game::copy_imported_editable_mesh(
                    scene.get(id).expect("live"),
                ) {
                    Ok(data) => data,
                    Err(error) => {
                        self.mesh_status = Some(error);
                        self.edit_notice = true;
                        return false;
                    }
                }
            } else {
                raf_render::editable::EditableMesh::from_primitive(primitive).to_scene_data()
            };
            let mut data = data;
            data.touch();
            if let Some(node) = scene.get_mut(id) {
                node.editable_mesh = Some(data);
            }
            changed = true;
        }
        self.edit_mode = NativeViewportEditMode::Mesh;
        self.edit_notice = false;
        self.mesh_axis = None;
        self.look_through = None;
        self.bridge
            .prepare_selected_edit_mesh(scene, self.selected.first().copied());
        self.bridge
            .edit_session_mut()
            .set_mode(MeshSelectMode::Vertex);
        self.refresh_mesh_status(scene);
        changed
    }

    pub(super) fn finish_mesh_edit(&mut self, scene: &mut SceneGraph, accept: bool) -> bool {
        let mut changed = false;
        if !accept {
            if let Some(snapshot) = self.mesh_entry_snapshot.take() {
                *scene = snapshot;
                changed = true;
            }
        } else {
            self.mesh_entry_snapshot = None;
        }
        self.mesh_last_exit_cancelled = !accept;
        self.mesh_last_secondary_click = None;
        self.edit_mode = NativeViewportEditMode::Object;
        self.mesh_axis = None;
        self.mesh_status = None;
        self.edit_notice = false;
        self.bridge.clear_edit_drag_state();
        self.bridge.edit_session_mut().release();
        changed
    }

    pub(super) fn mesh_face_selection(&self) -> Vec<u32> {
        self.bridge.edit_session().selected_faces.clone()
    }

    pub(super) fn mesh_extrude(&mut self, scene: &mut SceneGraph) -> bool {
        let faces = self.mesh_face_selection();
        if faces.is_empty() {
            self.mesh_status = Some("Extrude needs a selected face (press 3 first).".into());
            return false;
        }
        self.mutate_mesh(scene, |mesh| mesh.extrude_faces(&faces, 0.25).map(|_| ()))
    }

    pub(super) fn mesh_inset(&mut self, scene: &mut SceneGraph) -> bool {
        let faces = self.mesh_face_selection();
        if faces.is_empty() {
            self.mesh_status = Some("Inset needs a selected face (press 3 first).".into());
            return false;
        }
        self.mutate_mesh(scene, |mesh| mesh.inset_faces(&faces, 0.2).map(|_| ()))
    }

    pub(super) fn mesh_subdivide(&mut self, scene: &mut SceneGraph) -> bool {
        let faces = self.mesh_face_selection();
        if faces.is_empty() {
            self.mesh_status = Some("Subdivide needs a selected face (press 3 first).".into());
            return false;
        }
        self.mutate_mesh(scene, |mesh| mesh.subdivide_faces(&faces).map(|_| ()))
    }

    pub(super) fn mesh_delete_faces(&mut self, scene: &mut SceneGraph) -> bool {
        let faces = self.mesh_face_selection();
        if faces.is_empty() {
            self.mesh_status = Some("Delete needs a selected face (press 3 first).".into());
            return false;
        }
        let Some(id) = self.bridge.edit_session().node() else {
            return false;
        };
        self.begin_scene_edit(scene);
        let changed = scene
            .get_mut(id)
            .and_then(|node| node.editable_mesh.as_mut())
            .is_some_and(|mesh| {
                if mesh.delete_faces(&faces).is_err() {
                    return false;
                }
                mesh.touch();
                true
            });
        if changed {
            let emptied = scene
                .get(id)
                .and_then(|node| node.editable_mesh.as_ref())
                .is_none_or(|mesh| mesh.is_empty());
            if emptied {
                if let Some(node) = scene.get_mut(id) {
                    node.editable_mesh = None;
                }
            }
            if emptied {
                self.completed_scene_edit_snapshot = self.scene_edit_snapshot.take();
                self.finish_mesh_edit(scene, true);
                return true;
            }
            self.completed_scene_edit_snapshot = self.scene_edit_snapshot.take();
            self.bridge.edit_session_mut().clear_selection();
            self.refresh_mesh_status(scene);
        } else {
            self.scene_edit_snapshot = None;
        }
        changed
    }

    /// Double right-click on a face inserts a movable point and splits that
    /// triangle into three. This is the low-friction way to add topology
    /// without leaving Tab Mode or opening a modeling application.
    pub(super) fn mesh_poke_at(
        &mut self,
        scene: &mut SceneGraph,
        view_proj: &glam::Mat4,
        size: [f32; 2],
        pointer: [f32; 2],
    ) -> bool {
        let Some((face, point)) = self
            .bridge
            .pick_edit_face_point(scene, view_proj, size[0], size[1], pointer)
        else {
            self.mesh_status =
                Some("Right-click a face twice to add a point on its surface.".into());
            return false;
        };
        let Some(id) = self.bridge.edit_session().node() else {
            return false;
        };
        self.begin_scene_edit(scene);
        let inserted = scene
            .get_mut(id)
            .and_then(|node| node.editable_mesh.as_mut())
            .and_then(|mesh| mesh.poke_face(face, point).ok());
        if let Some(vertex) = inserted {
            self.completed_scene_edit_snapshot = self.scene_edit_snapshot.take();
            self.bridge
                .edit_session_mut()
                .set_mode(MeshSelectMode::Vertex);
            self.bridge.edit_session_mut().selected_vertices = vec![vertex];
            self.refresh_mesh_status(scene);
            true
        } else {
            self.scene_edit_snapshot = None;
            self.mesh_status = Some("Could not add a point to that face.".into());
            false
        }
    }

    pub(super) fn mutate_mesh(
        &mut self,
        scene: &mut SceneGraph,
        operation: impl FnOnce(&mut raf_core::scene::EditableMeshData) -> Result<(), String>,
    ) -> bool {
        let Some(id) = self.bridge.edit_session().node() else {
            return false;
        };
        self.begin_scene_edit(scene);
        let changed = scene
            .get_mut(id)
            .and_then(|node| node.editable_mesh.as_mut())
            .is_some_and(|mesh| {
                if operation(mesh).is_err() {
                    return false;
                }
                mesh.touch();
                true
            });
        if changed {
            self.completed_scene_edit_snapshot = self.scene_edit_snapshot.take();
            self.bridge.edit_session_mut().clear_selection();
            self.refresh_mesh_status(scene);
        } else {
            self.scene_edit_snapshot = None;
        }
        changed
    }
}
