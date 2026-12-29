//! Project/session persistence used by the native editor shell.
//!
//! This module owns file-backed project concerns only. It does not own Winit,
//! RafUI surfaces, scene editing or the Electronics domain.

use raf_core::project::{Project, ProjectType};
use raf_core::scene::SceneGraph;
use raf_core::session::{ProjectSession, ProjectSessionRegistry, SessionId};
use raf_nodes::NodeGraph;

pub(crate) fn initial_project() -> Option<Project> {
    let path = std::env::args_os().nth(1)?;
    Project::load(std::path::Path::new(&path)).ok()
}

pub(crate) fn game_capabilities(project_type: ProjectType) -> Vec<String> {
    if project_type != ProjectType::Game {
        return Vec::new();
    }
    [
        "game.add",
        "ui.document.read",
        "ui.document.create",
        "ui.document.apply",
        "ui.document.undo",
        "game.select",
        "game.rename",
        "game.delete",
        "game.duplicate",
        "game.set_transform",
        "game.move",
        "game.rotate",
        "game.scale",
        "game.color",
        "game.arrange_grid",
        "game.generate_prefab",
        "game.interaction",
        "game.mesh_asset",
        "game.light",
        "game.audio",
        "game.describe_scene",
        "game.focus",
        "game.update",
        "game.batch",
        "game.create_group",
        "game.reparent",
        "game.camera",
        "game.build",
        "game.reconcile",
        "game.repair",
        "game.plan",
        "game.commit",
        "game.cancel",
        "world.brief",
        "world.recipe",
        "world.script",
        "scene.visual_diff",
        "lighting.inspect",
        "lighting.set",
        "lighting.reset",
        "lighting.bake",
        "terrain.create",
        "terrain.pages.clear",
        "terrain.info",
        "terrain.sculpt",
        "terrain.paint",
        "terrain.road",
        "terrain.bake",
        "terrain.debug",
        "behavior.attach",
        "behavior.detach",
        "behavior.parameter",
        "prefab.capture",
        "prefab.instantiate",
        "assembly.revert",
        "assembly.update",
        "assembly.make_unique",
        "script.create",
        "script.write",
        "script.attach",
        "script.detach",
        "script.list",
        "script.validate",
        "script.run",
        "script.compile_nodes",
        "navigation.bake",
        "navigation.info",
        "navigation.debug",
        "project.gameplay_audit",
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

pub(crate) fn electronics_capabilities() -> Vec<String> {
    [
        "electronics.add_part",
        "electronics.wire",
        "electronics.set_value",
        "electronics.rotate",
        "electronics.delete",
        "electronics.select",
        "electronics.generate_circuit",
        "electronics.autolayout",
        "electronics.drc",
        "electronics.diagnose",
        "electronics.simulate",
        "electronics.netlist",
        "electronics.bom",
        "electronics.describe",
        "pcb.sync",
        "pcb.route_airwire",
        "pcb.set_board",
        "pcb.move",
        "pcb.rotate",
        "pcb.describe",
        "pcb.view3d",
        "pcb.view2d",
        "pcb.view3d.describe",
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

/// Commands that can be queried without selecting a domain executor.
///
/// The attached endpoint is project-scoped, but status/capability/session
/// inspection is not a Game or Electronics mutation. Keeping this list here
/// prevents the transport boundary from accidentally routing metadata into a
/// domain parser.
pub(crate) fn project_capabilities(project_type: ProjectType) -> Vec<String> {
    let mut capabilities = vec![
        "engine.status".to_string(),
        "engine.context".to_string(),
        "scene.outline".to_string(),
        "scene.query".to_string(),
        "scene.spatial_map".to_string(),
        "scene.design_audit".to_string(),
        "scene.inspect".to_string(),
        "selection.get".to_string(),
        "assets.catalog".to_string(),
        "assets.inspect".to_string(),
        "scripts.catalog".to_string(),
        "project.health".to_string(),
        "scene.verify".to_string(),
        "capabilities.list".to_string(),
        "capabilities.search".to_string(),
        "engine.features".to_string(),
        "project.info".to_string(),
        "project.save".to_string(),
        "project.settings.set".to_string(),
        "assets.delete".to_string(),
        "assets.refresh".to_string(),
        "session.list".to_string(),
        "session.create".to_string(),
        "session.rename".to_string(),
        "session.duplicate".to_string(),
        "session.mount_ui".to_string(),
        "workspace.describe".to_string(),
        "task.list".to_string(),
        "task.get".to_string(),
        "task.events".to_string(),
        "task.cancel".to_string(),
    ];
    if project_type == ProjectType::Game {
        capabilities.push("viewport.capture".to_string());
        capabilities.push("transaction.undo".to_string());
        capabilities.extend(
            [
                "runtime.capture",
                "runtime.state",
                "runtime.play",
                "runtime.pause",
                "runtime.resume",
                "runtime.step",
                "runtime.stop",
            ]
            .into_iter()
            .map(str::to_string),
        );
    }
    capabilities.extend(match project_type {
        ProjectType::Game => game_capabilities(project_type),
        ProjectType::Electronics => electronics_capabilities(),
    });
    capabilities
}

fn load_world_snapshot(root: &std::path::Path, path: &std::path::Path) -> SceneGraph {
    let mut scene = SceneGraph::load_ron(path);
    let report = raf_assets::material_document::resolve_scene_materials(root, &mut scene);
    for diagnostic in report.diagnostics.iter().take(8) {
        tracing::warn!(%diagnostic, "Material snapshot kept");
    }
    scene
}

#[allow(dead_code)]
pub(crate) fn initial_scene(project: Option<&Project>) -> SceneGraph {
    let Some(project) = project else {
        return SceneGraph::new();
    };
    let registry = ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
    let Some(session) = registry.active() else {
        return SceneGraph::new();
    };
    load_world_snapshot(
        &project.path,
        &session.path(&project.path, &session.scene_file),
    )
}

pub(crate) fn initial_scene_for_session(project: &Project, session_id: SessionId) -> SceneGraph {
    let registry = ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
    let Some(session) = registry
        .sessions
        .iter()
        .find(|session| session.id == session_id)
    else {
        return SceneGraph::new();
    };
    load_world_snapshot(
        &project.path,
        &session.path(&project.path, &session.scene_file),
    )
}

pub(crate) fn initial_node_graph(project: Option<&Project>) -> NodeGraph {
    let Some(project) = project else {
        return NodeGraph::new("Main");
    };
    let registry = ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
    let Some(session) = registry.active() else {
        return NodeGraph::new("Main");
    };
    let path = session.path(&project.path, &session.nodes_file);
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| ron::from_str::<NodeGraph>(&raw).ok())
        .map(|mut graph| {
            raf_nodes::catalog::hydrate_properties(&mut graph);
            graph
        })
        .unwrap_or_else(|| NodeGraph::new("Main"))
}

pub(crate) fn initial_node_graph_for_session(
    project: &Project,
    session_id: SessionId,
) -> NodeGraph {
    let registry = ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
    let Some(session) = registry
        .sessions
        .iter()
        .find(|session| session.id == session_id)
    else {
        return NodeGraph::new("Main");
    };
    let path = session.path(&project.path, &session.nodes_file);
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| ron::from_str::<NodeGraph>(&raw).ok())
        .map(|mut graph| {
            raf_nodes::catalog::hydrate_properties(&mut graph);
            graph
        })
        .unwrap_or_else(|| NodeGraph::new("Main"))
}

/// Persists project metadata/settings without rewriting scene documents.
pub(crate) fn save_project_settings(project: &Project) -> Result<(), String> {
    project.save().map_err(|error| error.to_string())
}

pub(crate) fn save_project_document(
    project: &Project,
    scene: &SceneGraph,
    node_graph: &NodeGraph,
) -> Result<(), String> {
    project.save().map_err(|error| error.to_string())?;
    let registry = ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
    save_project_document_for_session(project, registry.active_session, scene, node_graph)
}

pub(crate) fn save_project_document_for_session(
    project: &Project,
    session_id: SessionId,
    scene: &SceneGraph,
    node_graph: &NodeGraph,
) -> Result<(), String> {
    let registry = ProjectSessionRegistry::load_or_legacy(&project.path, project.project_type);
    let session: ProjectSession = registry
        .sessions
        .iter()
        .find(|session| session.id == session_id)
        .cloned()
        .ok_or_else(|| "project session was not found".to_string())?;
    session
        .ensure_storage(&project.path)
        .map_err(|error| format!("session storage: {error}"))?;
    scene
        .save_ron(&session.path(&project.path, &session.scene_file))
        .map_err(|error| format!("scene save: {error}"))?;
    let nodes_path = session.path(&project.path, &session.nodes_file);
    let nodes = ron::ser::to_string_pretty(node_graph, ron::ser::PrettyConfig::default())
        .map_err(|error| format!("nodes serialize: {error}"))?;
    std::fs::write(nodes_path, nodes).map_err(|error| format!("nodes save: {error}"))
}
