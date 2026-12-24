//! Live session switching shared by the editor UI and the attached API.
//!
//! The registry decides which session is active, but the live scene, node
//! graph, electronics documents and undo ledger belong to the editor. Both the
//! inspector and the attached command boundary reload the document through
//! this path, so changing the active session always changes what the editor
//! shows and what the next command observes.

use raf_core::project::{Project, ProjectType};
use raf_core::scene::SceneGraph;
use raf_core::session::SessionId;
use raf_core::TransactionLedger;

use crate::electronics_controller::NativeElectronicsEditor;
use crate::native_editor_runtime::NativeEditorRuntime;
use crate::native_project_controller::{
    initial_node_graph_for_session, initial_scene_for_session, save_project_document_for_session,
};

/// Reloads the live documents for `next_session`.
///
/// The previous session is saved first: the registry already points at the new
/// session, so writing the old scene through the registry would store it in
/// the wrong directory.
pub(crate) fn reload_session_documents(
    project: &Project,
    previous_session: SessionId,
    next_session: SessionId,
    scene: &mut SceneGraph,
    runtime: &mut NativeEditorRuntime,
    electronics_editor: &mut Option<NativeElectronicsEditor>,
    attached_ledger: &mut TransactionLedger,
) -> Result<(), String> {
    if previous_session == next_session {
        return Ok(());
    }
    save_project_document_for_session(project, previous_session, scene, runtime.node_graph())?;
    if project.project_type == ProjectType::Electronics {
        if let Some(editor) = electronics_editor.as_mut() {
            editor.save_to_session(project, previous_session)?;
        }
    }

    *scene = initial_scene_for_session(project, next_session);
    runtime.reset_document();
    runtime.set_node_graph(initial_node_graph_for_session(project, next_session));
    if project.project_type == ProjectType::Electronics {
        *electronics_editor = Some(NativeElectronicsEditor::from_project(project));
    }

    *attached_ledger = TransactionLedger::load_for_project(
        &project.path,
        crate::scene_history::scene_fingerprint(scene),
    );
    Ok(())
}
