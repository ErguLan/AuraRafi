use super::*;

impl GameViewportPort for NativeGameViewportController {
    fn selected_ids(&self) -> Vec<SceneNodeId> {
        self.selected.clone()
    }

    fn set_selected_ids(&mut self, ids: Vec<SceneNodeId>) {
        if self.edit_mode != NativeViewportEditMode::Mesh {
            self.selected = ids;
        }
    }

    fn focus_entity(&mut self, scene: &SceneGraph, id: Option<SceneNodeId>) {
        if let Some(id) = id {
            self.selected = vec![id];
        }
        self.focus_selection(scene);
    }

    fn set_look_through(&mut self, scene: &SceneGraph, id: Option<SceneNodeId>) {
        self.set_look_through(scene, id);
    }
}
